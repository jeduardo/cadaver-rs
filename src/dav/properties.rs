use std::error::Error;
use std::fmt::{self, Display, Formatter};

use roxmltree::{Document, Node};

use crate::{
    session::{DavSession, SessionError},
    terminal::CredentialPrompter,
};

/// A parsed `WebDAV` property status.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PropertyStatus {
    pub code: u16,
    pub reason: String,
}

/// One property returned by a PROPFIND response.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Property {
    pub namespace: String,
    pub name: String,
    pub value: Option<String>,
    pub status: Option<PropertyStatus>,
}

/// Properties and response status for one resource.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PropertyResultSet {
    pub href: String,
    pub response_status: Option<PropertyStatus>,
    pub properties: Vec<Property>,
}

/// Selects which properties a PROPFIND request returns.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum PropertySelection {
    All,
    Names,
    Named {
        namespace: Option<String>,
        name: String,
    },
}

/// Reports an invalid property response or request.
#[derive(Debug)]
pub(crate) enum PropertyError {
    InvalidResponse(String),
    InvalidName(String),
    MultiStatus(Vec<(String, PropertyStatus)>),
    Session(SessionError),
    HttpStatus(u16),
}

impl Display for PropertyError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidResponse(detail) => {
                write!(formatter, "invalid WebDAV property response: {detail}")
            }
            Self::InvalidName(name) => write!(
                formatter,
                "invalid property name: {}",
                crate::output::escape_terminal_controls(name)
            ),
            Self::MultiStatus(failures) => {
                let mut first = true;
                for (href, status) in failures {
                    if !first {
                        formatter.write_str(", ")?;
                    }
                    first = false;
                    write!(
                        formatter,
                        "{}: {} {}",
                        crate::output::escape_terminal_controls(href),
                        status.code,
                        crate::output::escape_terminal_controls(&status.reason)
                    )?;
                }
                Ok(())
            }
            Self::Session(error) => Display::fmt(error, formatter),
            Self::HttpStatus(status) => write!(formatter, "HTTP status {status}"),
        }
    }
}

impl Error for PropertyError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Session(error) => Some(error),
            _ => None,
        }
    }
}

impl From<SessionError> for PropertyError {
    fn from(error: SessionError) -> Self {
        Self::Session(error)
    }
}

pub(crate) fn parse_multistatus(body: &[u8]) -> Result<Vec<PropertyResultSet>, PropertyError> {
    let xml = std::str::from_utf8(body)
        .map_err(|error| PropertyError::InvalidResponse(error.to_string()))?;
    let document =
        Document::parse(xml).map_err(|error| PropertyError::InvalidResponse(error.to_string()))?;
    let root = document.root_element();
    if !is_dav(root, "multistatus") {
        return Err(PropertyError::InvalidResponse(
            "expected DAV:multistatus".to_owned(),
        ));
    }
    root.children()
        .filter(|node| is_dav(*node, "response"))
        .map(parse_result_set)
        .collect()
}

pub(crate) fn fetch(
    session: &mut DavSession,
    path: &str,
    selection: &PropertySelection,
    prompter: &mut impl CredentialPrompter,
) -> Result<Vec<PropertyResultSet>, PropertyError> {
    let body = propfind_body(selection)?;
    let response = session.request_with_headers(
        "PROPFIND",
        path,
        &[("Depth".to_owned(), "0".to_owned())],
        body.as_bytes(),
        prompter,
    )?;
    if response.status != 207 {
        return Err(PropertyError::HttpStatus(response.status));
    }
    parse_multistatus(&response.body)
}

pub(crate) fn patch(
    session: &mut DavSession,
    path: &str,
    namespace: Option<&str>,
    name: &str,
    value: Option<&str>,
    prompter: &mut impl CredentialPrompter,
) -> Result<(), PropertyError> {
    if !valid_property_name(name) {
        return Err(PropertyError::InvalidName(name.to_owned()));
    }
    let name = escape_xml(name);
    let namespace_attribute = namespace.map_or_else(String::new, |namespace| {
        format!(" xmlns=\"{}\"", escape_xml(namespace))
    });
    let body = match value {
        Some(value) => format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<D:propertyupdate xmlns:D=\"DAV:\"><D:set><D:prop><{name}{namespace_attribute}>{}</{name}></D:prop></D:set></D:propertyupdate>\n",
            escape_xml(value)
        ),
        None => format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<D:propertyupdate xmlns:D=\"DAV:\"><D:remove><D:prop><{name}{namespace_attribute}></{name}></D:prop></D:remove></D:propertyupdate>\n"
        ),
    };
    let response = session.request_with_headers(
        "PROPPATCH",
        path,
        &[(
            "Content-Type".to_owned(),
            "application/xml; charset=utf-8".to_owned(),
        )],
        body.as_bytes(),
        prompter,
    )?;
    patch_response_status(response.status, &response.body)
}

fn patch_response_status(status: u16, body: &[u8]) -> Result<(), PropertyError> {
    if status == 207 {
        let mut failures = Vec::new();
        for result in parse_multistatus(body)? {
            let href = result.href;
            for status in result.response_status.into_iter().chain(
                result
                    .properties
                    .into_iter()
                    .filter_map(|property| property.status),
            ) {
                if status.code != 424 && !(200..300).contains(&status.code) {
                    failures.push((href.clone(), status));
                }
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(PropertyError::MultiStatus(failures))
        }
    } else if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(PropertyError::HttpStatus(status))
    }
}

fn propfind_body(selection: &PropertySelection) -> Result<String, PropertyError> {
    let body = match selection {
        PropertySelection::All => {
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:propfind xmlns:D=\"DAV:\"><D:allprop/></D:propfind>".to_owned()
        }
        PropertySelection::Names => {
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:propfind xmlns:D=\"DAV:\"><D:propname/></D:propfind>".to_owned()
        }
        PropertySelection::Named { namespace, name } => {
            if !valid_property_name(name) {
                return Err(PropertyError::InvalidName(name.clone()));
            }
            let namespace_attribute = namespace.as_ref().map_or_else(String::new, |namespace| {
                format!(" xmlns=\"{}\"", escape_xml(namespace))
            });
            format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:propfind xmlns:D=\"DAV:\"><D:prop><{}{namespace_attribute}/></D:prop></D:propfind>",
                escape_xml(name)
            )
        }
    };
    Ok(body)
}

fn parse_result_set(node: Node<'_, '_>) -> Result<PropertyResultSet, PropertyError> {
    let href = node
        .children()
        .find(|child| is_dav(*child, "href"))
        .and_then(|child| child.text())
        .ok_or_else(|| PropertyError::InvalidResponse("response has no href".to_owned()))?
        .to_owned();
    let response_status = node
        .children()
        .find(|child| is_dav(*child, "status"))
        .and_then(|child| child.text())
        .map(parse_status)
        .transpose()?;
    let mut properties = Vec::new();
    for propstat in node.children().filter(|child| is_dav(*child, "propstat")) {
        let status = propstat
            .children()
            .find(|child| is_dav(*child, "status"))
            .and_then(|child| child.text())
            .map(parse_status)
            .transpose()?;
        if let Some(prop) = propstat.children().find(|child| is_dav(*child, "prop")) {
            properties.extend(prop.children().filter(Node::is_element).map(|property| {
                Property {
                    namespace: property.tag_name().namespace().unwrap_or("").to_owned(),
                    name: property.tag_name().name().to_owned(),
                    value: Some(
                        property
                            .descendants()
                            .filter(Node::is_text)
                            .filter_map(|descendant| descendant.text())
                            .collect(),
                    ),
                    status: status.clone(),
                }
            }));
        }
    }
    Ok(PropertyResultSet {
        href,
        response_status,
        properties,
    })
}

fn parse_status(value: &str) -> Result<PropertyStatus, PropertyError> {
    let mut parts = value.split_whitespace();
    let _version = parts.next();
    let code = parts
        .next()
        .and_then(|part| part.parse::<u16>().ok())
        .ok_or_else(|| PropertyError::InvalidResponse("invalid HTTP status".to_owned()))?;
    let reason = parts.collect::<Vec<_>>().join(" ");
    Ok(PropertyStatus { code, reason })
}

fn is_dav(node: Node<'_, '_>, name: &str) -> bool {
    node.is_element()
        && node.tag_name().namespace() == Some("DAV:")
        && node.tag_name().name() == name
}

fn valid_property_name(name: &str) -> bool {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    (first == '_' || first.is_alphabetic())
        && characters.all(|character| {
            character == '_'
                || character == '-'
                || character == '.'
                || character == '\u{fffd}'
                || character.is_alphanumeric()
        })
}

fn escape_xml(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            character => escaped.push(character),
        }
    }
    escaped
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test assertions use explicit failure messages"
)]
mod tests {
    use super::{
        PropertyError, PropertySelection, parse_multistatus, patch_response_status, propfind_body,
    };

    #[test]
    fn patch_rejects_a_failed_property_status_in_a_multistatus_response() {
        let xml = br#"<D:multistatus xmlns:D="DAV:"><D:response>
            <D:href>/item</D:href><D:propstat><D:prop><D:color/></D:prop>
            <D:status>HTTP/1.1 403 Forbidden</D:status></D:propstat>
            </D:response></D:multistatus>"#;

        let result = patch_response_status(207, xml);

        assert!(matches!(result, Err(PropertyError::MultiStatus(_))));
    }

    #[test]
    fn patch_ignores_failed_dependency_statuses() {
        let xml = br#"<D:multistatus xmlns:D="DAV:"><D:response>
            <D:href>/item</D:href><D:propstat><D:prop><D:color/></D:prop>
            <D:status>HTTP/1.1 424 Failed Dependency</D:status></D:propstat>
            </D:response></D:multistatus>"#;

        assert!(patch_response_status(207, xml).is_ok());
    }

    #[test]
    fn patch_reports_other_failures_alongside_failed_dependencies() {
        let xml = br#"<D:multistatus xmlns:D="DAV:"><D:response>
            <D:href>/item</D:href><D:propstat><D:prop><D:color/></D:prop>
            <D:status>HTTP/1.1 403 Forbidden</D:status></D:propstat>
            <D:propstat><D:prop><D:size/></D:prop>
            <D:status>HTTP/1.1 424 Failed Dependency</D:status></D:propstat>
            </D:response></D:multistatus>"#;

        let error = patch_response_status(207, xml).expect_err("failed propstat");

        assert_eq!("/item: 403 Forbidden", error.to_string());
    }

    #[test]
    fn patch_failure_escapes_bidi_characters_in_server_status_reasons() {
        let reason = "Forbidden\u{202e}";
        let xml = format!(
            "<D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>/item</D:href>\
             <D:propstat><D:prop><D:color/></D:prop><D:status>\
             HTTP/1.1 403 {reason}</D:status></D:propstat></D:response></D:multistatus>"
        );

        let error = patch_response_status(207, xml.as_bytes()).expect_err("failed propstat");
        let displayed = error.to_string();

        assert!(displayed.contains("Forbidden\\u{202e}"));
        assert!(!displayed.contains('\u{202e}'));
    }

    #[test]
    fn property_parser_preserves_namespaces_values_and_statuses() {
        let xml = br#"<D:multistatus xmlns:D="DAV:" xmlns:X="urn:example">
            <D:response><D:href>/item</D:href>
              <D:propstat><D:prop><X:color> blue </X:color></D:prop>
                <D:status>HTTP/1.1 200 OK</D:status></D:propstat>
              <D:propstat><D:prop><X:missing/></D:prop>
                <D:status>HTTP/1.1 404 Not Found</D:status></D:propstat>
            </D:response></D:multistatus>"#;

        let responses = parse_multistatus(xml).expect("valid multistatus");
        let properties = &responses.first().expect("one response").properties;
        let color = properties
            .iter()
            .find(|property| property.name == "color")
            .expect("color property");
        assert_eq!("urn:example", color.namespace);
        assert_eq!(Some(" blue "), color.value.as_deref());
        assert_eq!(Some(200), color.status.as_ref().map(|status| status.code));
        let missing = properties
            .iter()
            .find(|property| property.name == "missing")
            .expect("missing property");
        assert_eq!(Some(404), missing.status.as_ref().map(|status| status.code));
        assert_eq!(
            "Not Found",
            missing.status.as_ref().map_or("", |status| &status.reason)
        );
    }

    #[test]
    fn property_parser_keeps_properties_missing_from_the_response_empty() {
        let responses = parse_multistatus(
            br#"<D:multistatus xmlns:D="DAV:"><D:response><D:href>/item</D:href>
                <D:propstat><D:prop/></D:propstat></D:response></D:multistatus>"#,
        )
        .expect("valid empty multistatus");

        assert_eq!(0, responses.first().expect("one response").properties.len());
    }

    #[test]
    fn property_request_accepts_replacement_character_in_name() {
        let request = propfind_body(&PropertySelection::Named {
            namespace: None,
            name: "invalid-\u{fffd}".to_owned(),
        });

        assert!(request.is_ok());
    }

    #[test]
    fn property_request_escapes_the_namespace() {
        let request = propfind_body(&PropertySelection::Named {
            namespace: Some("urn:a&b".to_owned()),
            name: "color".to_owned(),
        })
        .expect("valid property name");

        assert!(request.contains("xmlns=\"urn:a&amp;b\""));
    }

    #[test]
    fn allprop_selection_is_supported() {
        assert!(
            propfind_body(&PropertySelection::All)
                .expect("all properties")
                .contains("<D:allprop/>")
        );
    }

    #[test]
    fn names_selection_is_supported() {
        assert!(
            propfind_body(&PropertySelection::Names)
                .expect("property names")
                .contains("<D:propname/>")
        );
    }
}
