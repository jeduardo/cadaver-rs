use std::error::Error;
use std::fmt::{self, Display, Formatter};

use reqwest::Url;
use roxmltree::{Document, Node};

use crate::{
    session::{DavSession, SessionError},
    terminal::{CredentialPrompter, Terminal, TerminalError},
};

/// The lock scope reported by a `WebDAV` server.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LockScope {
    Exclusive,
    Shared,
}

/// The lock depth reported by a `WebDAV` server.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LockDepth {
    Zero,
    Infinite,
}

/// The lock timeout reported by a `WebDAV` server.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LockTimeout {
    Infinite,
    Seconds(u64),
    Invalid,
}

/// One active lock returned by a lock discovery response.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Lock {
    pub token: String,
    pub root: String,
    pub depth: LockDepth,
    pub scope: LockScope,
    pub timeout: Option<LockTimeout>,
    pub owner: Option<String>,
}

/// One response row from a lock discovery request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LockResultSet {
    pub href: String,
    pub status: Option<(u16, String)>,
    pub locks: Vec<Lock>,
}

/// Reports an invalid lock response or request.
#[derive(Debug)]
pub(crate) enum LockError {
    InvalidResponse(String),
    InvalidToken,
    Session(SessionError),
    HttpStatus(u16),
    Redirect(String),
    Terminal(TerminalError),
}

impl Display for LockError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidResponse(detail) => {
                write!(formatter, "invalid WebDAV lock response: {detail}")
            }
            Self::InvalidToken => formatter.write_str("invalid lock token"),
            Self::Session(error) => Display::fmt(error, formatter),
            Self::HttpStatus(status) => write!(formatter, "HTTP status {status}"),
            Self::Redirect(url) => write!(formatter, "redirect to {url}"),
            Self::Terminal(error) => Display::fmt(error, formatter),
        }
    }
}

impl Error for LockError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Session(error) => Some(error),
            Self::Terminal(error) => Some(error),
            _ => None,
        }
    }
}

impl From<SessionError> for LockError {
    fn from(error: SessionError) -> Self {
        Self::Session(error)
    }
}

impl From<TerminalError> for LockError {
    fn from(error: TerminalError) -> Self {
        Self::Terminal(error)
    }
}

pub(crate) fn create(
    session: &mut DavSession,
    path: &str,
    is_collection: bool,
    scope: &str,
    depth: &str,
    owner: Option<&str>,
    prompter: &mut impl CredentialPrompter,
) -> Result<Lock, LockError> {
    let scope_tag = match scope {
        "exclusive" => "exclusive",
        "shared" => "shared",
        _ => return Err(LockError::InvalidResponse("invalid lock scope".to_owned())),
    };
    let lock_depth = if is_collection { depth } else { "0" };
    let depth_tag = match lock_depth {
        "0" => "0",
        "infinity" => "infinity",
        _ => return Err(LockError::InvalidResponse("invalid lock depth".to_owned())),
    };
    let owner = owner.map_or_else(String::new, |value| {
        format!("<D:owner>{}</D:owner>", escape_xml(value))
    });
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<D:lockinfo xmlns:D=\"DAV:\"><D:lockscope><D:{scope_tag}/></D:lockscope><D:locktype><D:write/></D:locktype>{owner}</D:lockinfo>\n"
    );
    let request_url = session.url_for_path(path)?;
    let response = session.request_with_headers(
        "LOCK",
        path,
        &[
            (
                "Content-Type".to_owned(),
                "application/xml; charset=utf-8".to_owned(),
            ),
            ("Depth".to_owned(), depth_tag.to_owned()),
        ],
        body.as_bytes(),
        prompter,
    )?;
    if let Some(url) = response
        .final_url
        .as_ref()
        .filter(|url| url.as_str() != request_url)
    {
        return Err(LockError::Redirect(url.to_string()));
    }
    if !(200..300).contains(&response.status) {
        return Err(LockError::HttpStatus(response.status));
    }
    let fallback_root = request_url;
    let mut lock = parse_lock_response(&response.body, &fallback_root)?;
    if Url::parse(&lock.root).is_err() {
        lock.root = fallback_root;
    }
    session.add_lock(lock.clone())?;
    Ok(lock)
}

pub(crate) fn unlock(
    session: &mut DavSession,
    path: &str,
    terminal: &mut Terminal,
) -> Result<bool, LockError> {
    let stored_lock = session.stored_lock(path)?;
    let token = match stored_lock.as_ref() {
        Some(lock) => lock.token.clone(),
        None => match terminal.read_line_without_editor("Enter locktoken: ")? {
            Some(token) if token.is_empty() => return Ok(false),
            Some(token) if is_valid_token(&token) => token,
            Some(_) => return Err(LockError::InvalidToken),
            None => return Ok(false),
        },
    };
    let response = session.request_with_headers(
        "UNLOCK",
        path,
        &[("Lock-Token".to_owned(), format!("<{token}>"))],
        &[],
        terminal,
    )?;
    if (200..300).contains(&response.status) {
        if let Some(lock) = stored_lock {
            session.remove_lock(&lock.token, &lock.root);
        }
        Ok(true)
    } else {
        Err(LockError::HttpStatus(response.status))
    }
}

pub(crate) fn parse_multistatus(body: &[u8]) -> Result<Vec<LockResultSet>, LockError> {
    let xml =
        std::str::from_utf8(body).map_err(|error| LockError::InvalidResponse(error.to_string()))?;
    let document =
        Document::parse(xml).map_err(|error| LockError::InvalidResponse(error.to_string()))?;
    let root = document.root_element();
    if !is_dav(root, "multistatus") {
        return Err(LockError::InvalidResponse(
            "expected DAV:multistatus".to_owned(),
        ));
    }
    root.children()
        .filter(|node| is_dav(*node, "response"))
        .map(parse_result_set)
        .collect()
}

pub(crate) fn parse_lock_response(body: &[u8], fallback_root: &str) -> Result<Lock, LockError> {
    let xml =
        std::str::from_utf8(body).map_err(|error| LockError::InvalidResponse(error.to_string()))?;
    let document =
        Document::parse(xml).map_err(|error| LockError::InvalidResponse(error.to_string()))?;
    document
        .root()
        .descendants()
        .find(|node| is_dav(*node, "activelock"))
        .map(|node| parse_active_lock(node, fallback_root))
        .transpose()?
        .ok_or_else(|| LockError::InvalidResponse("no active lock".to_owned()))
}

pub(crate) fn discover(
    session: &mut DavSession,
    path: &str,
    prompter: &mut impl CredentialPrompter,
) -> Result<Vec<LockResultSet>, LockError> {
    let body = concat!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>",
        "<D:propfind xmlns:D=\"DAV:\"><D:prop><D:lockdiscovery/>",
        "</D:prop></D:propfind>"
    );
    let response = session.request_with_headers(
        "PROPFIND",
        path,
        &[("Depth".to_owned(), "0".to_owned())],
        body.as_bytes(),
        prompter,
    )?;
    if response.status != 207 {
        return Err(LockError::HttpStatus(response.status));
    }
    parse_multistatus(&response.body)
}

fn parse_result_set(node: Node<'_, '_>) -> Result<LockResultSet, LockError> {
    let href = node
        .children()
        .find(|child| is_dav(*child, "href"))
        .and_then(|child| child.text())
        .ok_or_else(|| LockError::InvalidResponse("response has no href".to_owned()))?
        .to_owned();
    let mut status = None;
    let mut locks = Vec::new();
    for child in node.children() {
        if is_dav(child, "status") {
            status = child.text().map(parse_status).transpose()?;
        }
        if !is_dav(child, "propstat") {
            continue;
        }
        let property = child.children().find(|node| is_dav(*node, "prop"));
        let Some(discovery) = property.and_then(|node| {
            node.children()
                .find(|property_node| is_dav(*property_node, "lockdiscovery"))
        }) else {
            continue;
        };
        for active in discovery
            .children()
            .filter(|node| is_dav(*node, "activelock"))
        {
            locks.push(parse_active_lock(active, &href)?);
        }
    }
    Ok(LockResultSet {
        href,
        status,
        locks,
    })
}

fn parse_active_lock(node: Node<'_, '_>, fallback_root: &str) -> Result<Lock, LockError> {
    let mut token = None;
    let mut root = None;
    let mut depth = LockDepth::Zero;
    let mut scope = LockScope::Exclusive;
    let mut timeout = None;
    let mut owner = None;
    for child in node.children() {
        if is_dav(child, "depth") {
            let value = child.text().unwrap_or_default().trim();
            depth = if value.eq_ignore_ascii_case("infinity") {
                LockDepth::Infinite
            } else if value == "0" {
                LockDepth::Zero
            } else {
                return Err(LockError::InvalidResponse("invalid lock depth".to_owned()));
            };
        } else if is_dav(child, "lockscope") {
            if child.children().any(|item| is_dav(item, "shared")) {
                scope = LockScope::Shared;
            }
        } else if is_dav(child, "timeout") {
            timeout = child.text().map(parse_timeout);
        } else if is_dav(child, "owner") {
            owner = Some(node_text(child));
        } else if is_dav(child, "locktoken") {
            token = child
                .descendants()
                .find(|item| is_dav(*item, "href"))
                .map(node_text);
        } else if is_dav(child, "lockroot") {
            root = child
                .descendants()
                .find(|item| is_dav(*item, "href"))
                .map(node_text);
        }
    }
    let token = token
        .filter(|value| is_valid_token(value))
        .ok_or_else(|| LockError::InvalidResponse("active lock has no valid token".to_owned()))?;
    Ok(Lock {
        token,
        root: root
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| fallback_root.to_owned()),
        depth,
        scope,
        timeout,
        owner: owner.filter(|value| !value.is_empty()),
    })
}

fn node_text(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(Node::is_text)
        .filter_map(|descendant| descendant.text())
        .collect::<String>()
        .trim()
        .to_owned()
}

pub(crate) fn is_valid_token(value: &str) -> bool {
    !value.is_empty()
        && value.chars().all(|character| {
            !character.is_control() && !character.is_whitespace() && !matches!(character, '<' | '>')
        })
}

fn parse_timeout(value: &str) -> LockTimeout {
    let value = value.trim();
    if value.eq_ignore_ascii_case("infinite") {
        LockTimeout::Infinite
    } else if let Some(seconds) = value.strip_prefix("Second-") {
        seconds
            .parse::<u64>()
            .map_or(LockTimeout::Invalid, LockTimeout::Seconds)
    } else {
        LockTimeout::Invalid
    }
}

fn parse_status(value: &str) -> Result<(u16, String), LockError> {
    let mut parts = value.split_whitespace();
    let _version = parts.next();
    let code = parts
        .next()
        .and_then(|part| part.parse::<u16>().ok())
        .ok_or_else(|| LockError::InvalidResponse("invalid HTTP status".to_owned()))?;
    Ok((code, parts.collect::<Vec<_>>().join(" ")))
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

fn is_dav(node: Node<'_, '_>, name: &str) -> bool {
    node.is_element()
        && node.tag_name().namespace() == Some("DAV:")
        && node.tag_name().name() == name
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test assertions use explicit failure messages"
)]
mod tests {
    use super::{LockDepth, LockScope, LockTimeout, is_valid_token, parse_multistatus};

    #[test]
    fn lock_tokens_reject_whitespace_and_header_delimiters() {
        assert!(!is_valid_token("opaquelocktoken:has space"));
        assert!(!is_valid_token("opaquelocktoken:line\nbreak"));
        assert!(!is_valid_token("opaquelocktoken:<value>"));
        assert!(is_valid_token("opaquelocktoken:valid-token"));
    }

    #[test]
    fn lock_parser_reads_token_root_scope_and_timeout() {
        let xml = br#"<D:multistatus xmlns:D="DAV:"><D:response>
            <D:href>/item</D:href><D:propstat><D:prop><D:lockdiscovery>
              <D:activelock><D:locktype><D:write/></D:locktype>
                <D:lockscope><D:shared/></D:lockscope><D:depth>infinity</D:depth>
                <D:owner>owner@example.test</D:owner><D:timeout>Second-30</D:timeout>
                <D:locktoken><D:href>opaquelocktoken:one</D:href></D:locktoken>
                <D:lockroot><D:href>http://host/item</D:href></D:lockroot>
              </D:activelock></D:lockdiscovery></D:prop>
              <D:status>HTTP/1.1 200 OK</D:status></D:propstat>
            </D:response></D:multistatus>"#;

        let responses = parse_multistatus(xml).expect("valid lock response");
        let lock = responses
            .first()
            .and_then(|response| response.locks.first())
            .expect("one active lock");
        assert_eq!("opaquelocktoken:one", lock.token);
        assert_eq!("http://host/item", lock.root);
        assert_eq!(LockDepth::Infinite, lock.depth);
        assert_eq!(LockScope::Shared, lock.scope);
        assert_eq!(Some(LockTimeout::Seconds(30)), lock.timeout);
        assert_eq!(Some("owner@example.test"), lock.owner.as_deref());
    }

    #[test]
    fn lock_parser_keeps_optional_owner_and_timeout_absent() {
        let xml = br#"<D:multistatus xmlns:D="DAV:"><D:response>
            <D:href>/item</D:href><D:propstat><D:prop><D:lockdiscovery>
              <D:activelock><D:locktype><D:write/></D:locktype>
                <D:lockscope><D:exclusive/></D:lockscope><D:depth>0</D:depth>
                <D:locktoken><D:href>opaquelocktoken:one</D:href></D:locktoken>
                <D:lockroot><D:href>http://host/item</D:href></D:lockroot>
              </D:activelock></D:lockdiscovery></D:prop>
              <D:status>HTTP/1.1 200 OK</D:status></D:propstat>
            </D:response></D:multistatus>"#;

        let responses = parse_multistatus(xml).expect("valid lock response");
        let lock = responses
            .first()
            .and_then(|response| response.locks.first())
            .expect("one active lock");
        assert_eq!(LockDepth::Zero, lock.depth);
        assert_eq!(LockScope::Exclusive, lock.scope);
        assert_eq!(None, lock.timeout);
        assert_eq!(None, lock.owner);
    }
}
