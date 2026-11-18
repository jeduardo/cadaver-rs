use std::error::Error;
use std::fmt::{self, Display, Formatter};

use reqwest::StatusCode;
use roxmltree::{Document, Node};

use crate::{
    session::{DavSession, SessionError},
    terminal::CredentialPrompter,
};

use super::path::{PathError, PathKind, resolve_remote_path};

const PROPFIND_BODY: &[u8] = concat!(
    "<D:propfind xmlns:D='DAV:'>",
    "<D:prop><D:getcontentlength/><D:getlastmodified/>",
    "<D:resourcetype/></D:prop></D:propfind>"
)
.as_bytes();

/// Holds the metadata cadaver displays for one `WebDAV` resource.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Resource {
    /// Escaped URI path returned by the server.
    pub href: String,
    /// Whether the resource is a collection.
    pub is_collection: bool,
    /// Resource size in bytes.
    pub size: u64,
    /// HTTP modification date returned by the server.
    pub last_modified: Option<String>,
}

/// Holds one collection path and its child resources.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionListing {
    /// Escaped collection URI path.
    pub path: String,
    /// Resources below the collection.
    pub resources: Vec<Resource>,
}

/// Reports a path, request, or multistatus response error.
#[derive(Debug)]
pub enum ResourceError {
    /// A remote path could not be resolved.
    Path(PathError),
    /// A `WebDAV` request failed.
    Session(SessionError),
    /// The server returned a non-success HTTP status.
    HttpStatus { status: u16, path: String },
    /// The XML body could not be parsed as a DAV multistatus.
    InvalidMultistatus(String),
    /// A response did not contain an href.
    MissingHref,
    /// A content length was not an unsigned integer.
    InvalidSize(String),
    /// The requested path did not name a collection.
    NotCollection(String),
}

impl Display for ResourceError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(error) => Display::fmt(error, formatter),
            Self::Session(error) => Display::fmt(error, formatter),
            Self::HttpStatus { status, path } => {
                let display_path = crate::output::escape_terminal_controls(path);
                write!(
                    formatter,
                    "Could not access {display_path} (not WebDAV-enabled?):\n{} {status}",
                    status_reason(*status)
                )
            }
            Self::InvalidMultistatus(detail) => {
                let display_detail = crate::output::escape_terminal_controls(detail);
                write!(
                    formatter,
                    "Could not parse WebDAV response: {display_detail}"
                )
            }
            Self::MissingHref => formatter.write_str("WebDAV response has no href"),
            Self::InvalidSize(value) => {
                let display_value = crate::output::escape_terminal_controls(value);
                write!(formatter, "Invalid WebDAV content length: {display_value}")
            }
            Self::NotCollection(path) => {
                let display_path = crate::output::escape_terminal_controls(path);
                write!(formatter, "Resource `{display_path}' is not a collection")
            }
        }
    }
}

impl Error for ResourceError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Path(error) => Some(error),
            Self::Session(error) => Some(error),
            _ => None,
        }
    }
}

impl From<PathError> for ResourceError {
    fn from(error: PathError) -> Self {
        Self::Path(error)
    }
}

impl From<SessionError> for ResourceError {
    fn from(error: SessionError) -> Self {
        Self::Session(error)
    }
}

/// Parses resource metadata from a DAV multistatus response.
#[doc = "# Errors\nReturns `ResourceError` when the response is invalid."]
pub fn parse_multistatus(body: &[u8]) -> Result<Vec<Resource>, ResourceError> {
    let body = std::str::from_utf8(body)
        .map_err(|error| ResourceError::InvalidMultistatus(error.to_string()))?;
    let document = Document::parse(body)
        .map_err(|error| ResourceError::InvalidMultistatus(error.to_string()))?;
    let root = document.root_element();
    if !is_dav_element(root, "multistatus") {
        return Err(ResourceError::InvalidMultistatus(
            "expected DAV:multistatus".to_owned(),
        ));
    }

    root.children()
        .filter(|node| is_dav_element(*node, "response"))
        .map(parse_response)
        .collect()
}

/// Changes the active collection after its PROPFIND confirms it exists.
#[doc = "# Errors\nReturns `ResourceError` for request or path failures."]
pub fn change_directory(
    session: &mut DavSession,
    path: &str,
    prompter: &mut impl CredentialPrompter,
) -> Result<(), ResourceError> {
    let uri_path = resolve_remote_path(session.current_path(), path, PathKind::Collection)?;
    let response = session.request_with_headers(
        "PROPFIND",
        &uri_path,
        &[("Depth".to_owned(), "0".to_owned())],
        PROPFIND_BODY,
        prompter,
    )?;
    if response.status != 207 {
        return Err(ResourceError::HttpStatus {
            status: response.status,
            path: uri_path,
        });
    }

    let resources = parse_multistatus(&response.body)?;
    let collection_exists = resources
        .iter()
        .any(|resource| resource.href == uri_path && resource.is_collection);
    if !collection_exists {
        return Err(ResourceError::NotCollection(uri_path));
    }
    session.set_current_path(uri_path);
    Ok(())
}

/// Fetches and parses a collection listing.
#[doc = "# Errors\nReturns `ResourceError` for request or response failures."]
pub fn list_collection(
    session: &mut DavSession,
    path: Option<&str>,
    prompter: &mut impl CredentialPrompter,
) -> Result<CollectionListing, ResourceError> {
    let uri_path = match path {
        Some(path) => resolve_remote_path(session.current_path(), path, PathKind::Collection)?,
        None => session.current_path().to_owned(),
    };
    let response = session.request_with_headers(
        "PROPFIND",
        &uri_path,
        &[("Depth".to_owned(), "1".to_owned())],
        PROPFIND_BODY,
        prompter,
    )?;
    if response.status != 207 {
        return Err(ResourceError::HttpStatus {
            status: response.status,
            path: uri_path,
        });
    }

    let mut resources = parse_multistatus(&response.body)?;
    resources.retain(|resource| resource.href != uri_path);
    resources.sort_by(|left, right| {
        right
            .is_collection
            .cmp(&left.is_collection)
            .then_with(|| left.href.cmp(&right.href))
    });
    Ok(CollectionListing {
        path: uri_path,
        resources,
    })
}

fn parse_response(response: Node<'_, '_>) -> Result<Resource, ResourceError> {
    let href = child_named(response, "href")
        .and_then(|node| node.text())
        .ok_or(ResourceError::MissingHref)?
        .to_owned();
    let properties = response
        .children()
        .filter(|node| is_dav_element(*node, "propstat"))
        .find_map(successful_properties);
    let property_nodes = properties.map_or_else(Vec::new, |node| {
        node.children().filter(Node::is_element).collect()
    });
    let resource_type = property_nodes
        .iter()
        .find(|node| is_dav_element(**node, "resourcetype"));
    let is_collection = resource_type.is_some_and(|node| {
        node.children()
            .any(|child| is_dav_element(child, "collection"))
    });
    let size_text = property_nodes
        .iter()
        .find(|node| is_dav_element(**node, "getcontentlength"))
        .and_then(Node::text);
    let size = size_text.map_or(Ok(0), |value| {
        value
            .parse::<u64>()
            .map_err(|_| ResourceError::InvalidSize(value.to_owned()))
    })?;
    let last_modified = property_nodes
        .iter()
        .find(|node| is_dav_element(**node, "getlastmodified"))
        .and_then(Node::text)
        .map(str::to_owned);

    Ok(Resource {
        href,
        is_collection,
        size,
        last_modified,
    })
}

fn successful_properties<'a, 'input>(stat: Node<'a, 'input>) -> Option<Node<'a, 'input>> {
    let status = child_named(stat, "status")?.text()?;
    let code = status.split_whitespace().nth(1)?;
    if !code.starts_with('2') {
        return None;
    }
    child_named(stat, "prop")
}

fn child_named<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|child| is_dav_element(*child, name))
}

fn is_dav_element(node: Node<'_, '_>, name: &str) -> bool {
    node.is_element()
        && node.tag_name().namespace() == Some("DAV:")
        && node.tag_name().name() == name
}

fn status_reason(status: u16) -> String {
    StatusCode::from_u16(status)
        .ok()
        .and_then(|status| status.canonical_reason().map(str::to_owned))
        .unwrap_or_else(|| "Unknown status".to_owned())
}
