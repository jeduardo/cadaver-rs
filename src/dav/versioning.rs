use std::{
    error::Error,
    fmt::{self, Display, Formatter, Write as FmtWrite},
};

use crate::{
    output,
    session::{DavResponse, DavSession, SessionError},
    terminal::CredentialPrompter,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct HistoryEntry {
    pub href: String,
    pub version_name: Option<String>,
    pub content_length: u64,
    pub last_modified: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum VersioningResponseError {
    InvalidXml(String),
    ExpectedMultistatus,
    MissingHref,
    InvalidStructure(String),
}

impl Display for VersioningResponseError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidXml(detail) => {
                write!(formatter, "Could not parse WebDAV response: {detail}")
            }
            Self::ExpectedMultistatus => formatter.write_str(concat!(
                "Could not parse WebDAV response: expected ",
                "DAV:multistatus"
            )),
            Self::MissingHref => formatter.write_str(concat!(
                "XML : No href info in the ",
                "<response>...</response>"
            )),
            Self::InvalidStructure(detail) => formatter.write_str(detail),
        }
    }
}

impl Error for VersioningResponseError {}

#[derive(Debug)]
pub(crate) enum VersioningError {
    Session(SessionError),
    HttpStatus { status: u16, reason: String },
    Response(VersioningResponseError),
}

impl Display for VersioningError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Session(error) => Display::fmt(error, formatter),
            Self::HttpStatus { status, reason } => {
                write!(formatter, "{status} {reason}")
            }
            Self::Response(error) => Display::fmt(error, formatter),
        }
    }
}

impl Error for VersioningError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Session(error) => Some(error),
            Self::HttpStatus { .. } => None,
            Self::Response(error) => Some(error),
        }
    }
}

impl From<SessionError> for VersioningError {
    fn from(error: SessionError) -> Self {
        Self::Session(error)
    }
}

impl From<VersioningResponseError> for VersioningError {
    fn from(error: VersioningResponseError) -> Self {
        Self::Response(error)
    }
}

const HISTORY_REPORT: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"utf-8\" ?>",
    "<D:version-tree xmlns:D=\"DAV:\">",
    " <D:prop>",
    "  <D:version-name/>",
    "  <D:creator-displayname/>",
    "  <D:getcontentlength/>",
    "  <D:getlastmodified/>",
    "  <D:successor-set/>",
    " </D:prop>",
    "</D:version-tree>"
);

pub(crate) fn request_action(
    session: &mut DavSession,
    method: &str,
    path: &str,
    prompter: &mut impl CredentialPrompter,
) -> Result<(), VersioningError> {
    let response = session.request(method, path, &[], prompter)?;
    check_success(&response)?;
    Ok(())
}

pub(crate) fn request_label(
    session: &mut DavSession,
    path: &str,
    action: &str,
    label: &str,
    prompter: &mut impl CredentialPrompter,
) -> Result<(), VersioningError> {
    let action = action.to_ascii_lowercase();
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\" ?>\n\
         <D:label xmlns:D=\"DAV:\">\n\
         <D:{action}><D:label-name>{}</D:label-name></D:{action}>\n\
         </D:label>\n",
        escape_xml(label)
    );
    let headers = vec![("Content-Type".to_owned(), "application/xml".to_owned())];
    let response =
        session.request_with_headers("LABEL", path, &headers, body.as_bytes(), prompter)?;
    check_success(&response)?;
    Ok(())
}

pub(crate) fn history(
    session: &mut DavSession,
    path: &str,
    prompter: &mut impl CredentialPrompter,
) -> Result<Vec<HistoryEntry>, VersioningError> {
    let headers = vec![("Content-Type".to_owned(), "application/xml".to_owned())];
    let response = session.request_with_headers(
        "REPORT",
        path,
        &headers,
        HISTORY_REPORT.as_bytes(),
        prompter,
    )?;
    check_success(&response)?;
    parse_report(&response.body).map_err(Into::into)
}

fn check_success(response: &DavResponse) -> Result<(), VersioningError> {
    if (200..300).contains(&response.status) {
        return Ok(());
    }
    let reason = reqwest::StatusCode::from_u16(response.status)
        .ok()
        .and_then(|status| status.canonical_reason())
        .unwrap_or("Unknown Status")
        .to_owned();
    Err(VersioningError::HttpStatus {
        status: response.status,
        reason,
    })
}

pub(crate) fn history_text(entries: &[HistoryEntry]) -> Result<String, fmt::Error> {
    let count = entries.len();
    let noun = if count == 1 { "version" } else { "versions" };
    let mut text = String::new();
    writeln!(text, " {count} {noun} in history:")?;
    for entry in entries {
        let version_name =
            output::escape_terminal_controls(entry.version_name.as_deref().unwrap_or_default());
        let time = output::search_result_time(entry.last_modified.as_deref());
        writeln!(
            text,
            "{:<40} {:>10}  {time} <{version_name}>",
            output::escape_terminal_controls(&entry.href),
            entry.content_length
        )?;
    }
    Ok(text)
}

fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\"', "&quot;")
        .replace('\'', "&apos;")
}

pub(crate) fn parse_report(body: &[u8]) -> Result<Vec<HistoryEntry>, VersioningResponseError> {
    let xml = std::str::from_utf8(body)
        .map_err(|error| VersioningResponseError::InvalidXml(error.to_string()))?;
    let document = roxmltree::Document::parse(xml)
        .map_err(|error| VersioningResponseError::InvalidXml(error.to_string()))?;
    let root = document.root_element();
    if !is_dav(root, "multistatus") {
        return Err(VersioningResponseError::ExpectedMultistatus);
    }
    validate_report_structure(root)?;

    let mut entries = root
        .children()
        .filter(|node| is_dav(*node, "response"))
        .map(parse_history_entry)
        .collect::<Result<Vec<_>, _>>()?;
    entries.reverse();
    Ok(entries)
}

fn validate_report_structure(root: roxmltree::Node<'_, '_>) -> Result<(), VersioningResponseError> {
    for node in root.descendants().filter(roxmltree::Node::is_element) {
        if is_dav(node, "response") && node.parent_element().is_some_and(|parent| parent != root) {
            let closing = if node.ancestors().any(|ancestor| is_dav(ancestor, "prop")) {
                "prop"
            } else {
                "response"
            };
            return Err(VersioningResponseError::InvalidStructure(format!(
                "XML : </{closing}> is in the wrong place"
            )));
        }
        if is_dav(node, "prop")
            && !node
                .ancestors()
                .any(|ancestor| is_dav(ancestor, "response"))
        {
            return Err(VersioningResponseError::InvalidStructure(
                "XML : <prop> is in the wrong place".to_owned(),
            ));
        }
        if is_dav(node, "href")
            && !node
                .ancestors()
                .any(|ancestor| is_dav(ancestor, "response"))
        {
            return Err(VersioningResponseError::InvalidStructure(
                "XML : </href> is in the wrong place".to_owned(),
            ));
        }
    }
    Ok(())
}

fn parse_history_entry(
    response: roxmltree::Node<'_, '_>,
) -> Result<HistoryEntry, VersioningResponseError> {
    let href = response
        .descendants()
        .find(|node| is_dav(*node, "href"))
        .and_then(|node| node.text())
        .map(str::to_owned)
        .ok_or(VersioningResponseError::MissingHref)?;
    let mut entry = HistoryEntry {
        href,
        version_name: None,
        content_length: 0,
        last_modified: None,
    };
    for property in response.descendants().filter(roxmltree::Node::is_element) {
        let value = property.text().unwrap_or_default();
        match (property.tag_name().namespace(), property.tag_name().name()) {
            (Some("DAV:"), "version-name") => entry.version_name = Some(value.to_owned()),
            (Some("DAV:"), "getcontentlength") => {
                entry.content_length = value.parse().unwrap_or(0);
            }
            (Some("DAV:"), "getlastmodified") => {
                entry.last_modified = Some(value.to_owned());
            }
            _ => {}
        }
    }
    Ok(entry)
}

fn is_dav(node: roxmltree::Node<'_, '_>, name: &str) -> bool {
    node.is_element()
        && node.tag_name().namespace() == Some("DAV:")
        && node.tag_name().name() == name
}

#[cfg(test)]
mod tests {
    use super::{HistoryEntry, VersioningResponseError, parse_report};

    #[test]
    fn report_entries_preserve_fields_and_reverse_response_order()
    -> Result<(), VersioningResponseError> {
        let body = br#"<D:multistatus xmlns:D="DAV:">
            <D:response><D:href>/item?version=1</D:href><D:propstat>
            <D:prop><D:version-name>1</D:version-name>
            <D:creator-displayname>first author</D:creator-displayname>
            <D:getcontentlength>4</D:getcontentlength>
            <D:getlastmodified>Tue, 01 Jan 2019 00:00:00 GMT</D:getlastmodified>
            </D:prop></D:propstat></D:response>
            <D:response><D:href>/item?version=2</D:href><D:propstat>
            <D:prop><D:version-name>2</D:version-name>
            <D:getcontentlength>8</D:getcontentlength></D:prop></D:propstat>
            </D:response></D:multistatus>"#;

        let entries = parse_report(body)?;

        assert_eq!(
            vec![
                HistoryEntry {
                    href: "/item?version=2".to_owned(),
                    version_name: Some("2".to_owned()),
                    content_length: 8,
                    last_modified: None,
                },
                HistoryEntry {
                    href: "/item?version=1".to_owned(),
                    version_name: Some("1".to_owned()),
                    content_length: 4,
                    last_modified: Some("Tue, 01 Jan 2019 00:00:00 GMT".to_owned()),
                },
            ],
            entries
        );
        Ok(())
    }

    #[test]
    fn report_href_outside_response_returns_legacy_error() {
        let body = br#"<D:multistatus xmlns:D="DAV:"><D:href>/item</D:href>
            </D:multistatus>"#;

        assert_eq!(
            Err(VersioningResponseError::InvalidStructure(
                "XML : </href> is in the wrong place".to_owned()
            )),
            parse_report(body)
        );
    }

    #[test]
    fn report_property_outside_response_returns_legacy_error() {
        let body = br#"<D:multistatus xmlns:D="DAV:"><D:prop/>
            </D:multistatus>"#;

        assert_eq!(
            Err(VersioningResponseError::InvalidStructure(
                "XML : <prop> is in the wrong place".to_owned()
            )),
            parse_report(body)
        );
    }

    #[test]
    fn nested_response_inside_property_returns_legacy_error() {
        let body = br#"<D:multistatus xmlns:D="DAV:"><D:response>
            <D:href>/outer</D:href><D:prop><D:response>
            <D:href>/inner</D:href></D:response></D:prop>
            </D:response></D:multistatus>"#;

        assert_eq!(
            Err(VersioningResponseError::InvalidStructure(
                "XML : </prop> is in the wrong place".to_owned()
            )),
            parse_report(body)
        );
    }

    #[test]
    fn report_without_response_href_returns_legacy_error() {
        let body = br#"<D:multistatus xmlns:D="DAV:"><D:response>
            <D:propstat><D:prop/></D:propstat></D:response></D:multistatus>"#;

        assert_eq!(
            Err(VersioningResponseError::MissingHref),
            parse_report(body)
        );
    }
}
