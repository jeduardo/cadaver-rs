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
    "<D:propfind xmlns:D='DAV:' xmlns:A='http://apache.org/dav/props/'>",
    "<D:prop><D:getcontentlength/><D:getlastmodified/>",
    "<D:resourcetype/><D:checked-in/><D:checked-out/>",
    "<A:executable/></D:prop></D:propfind>"
)
.as_bytes();

/// Shows whether a version-controlled resource is checked in or out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VersionControlState {
    /// The resource has a checked-in version.
    CheckedIn,
    /// The resource is checked out.
    CheckedOut,
}

/// Holds the metadata cadaver displays for one `WebDAV` resource.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Resource {
    /// Escaped URI path returned by the server.
    pub href: String,
    /// Whether the resource is a collection.
    pub is_collection: bool,
    /// Resource size in bytes.
    pub size: u64,
    /// Whether the server marks the resource executable.
    pub is_executable: bool,
    /// Version control state returned by the server.
    pub version_control_state: Option<VersionControlState>,
    /// HTTP modification date returned by the server.
    pub last_modified: Option<String>,
    /// Failed status for properties required to list the resource.
    pub failure: Option<ResourceFailure>,
}

/// A failed response status for a resource listing row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResourceFailure {
    /// HTTP status code.
    pub status: u16,
    /// HTTP reason phrase.
    pub reason: String,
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
    /// A resource operation returned a non-success HTTP status.
    OperationStatus(u16),
    /// The resource is a collection and cannot be removed with `delete`.
    IsCollection(String),
    /// The source is a collection, but the destination is not.
    CollectionDestinationRequired { source: String, destination: String },
    /// The XML body could not be parsed as a DAV multistatus.
    InvalidMultistatus(String),
    /// A response did not contain an href.
    MissingHref,
    /// A content length was not an unsigned integer.
    InvalidSize(String),
    /// The requested path did not name a collection.
    NotCollection(String),
    /// A `cd -` command has no previous collection to restore.
    NoPreviousCollection,
    /// The server returned a different resource href than the requested path.
    MismatchedHref { requested: String, found: String },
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
                    "Could not access {display_path} (not WebDAV-enabled?):\n{status} {}",
                    status_reason(*status)
                )
            }
            Self::OperationStatus(status) => {
                write!(formatter, "{} {status}", status_reason(*status))
            }
            Self::IsCollection(path) => {
                let display_path = crate::output::escape_terminal_controls(path);
                write!(
                    formatter,
                    "is a collection resource.\nThe `rm' command cannot be used to delete a collection.\nUse `rmcol {display_path}' to delete this collection and ALL its contents."
                )
            }
            Self::CollectionDestinationRequired {
                source,
                destination,
            } => {
                let display_source = crate::output::escape_terminal_controls(source);
                let display_destination = crate::output::escape_terminal_controls(destination);
                write!(
                    formatter,
                    "Error: Refusing to copy collection '{display_source}' to non-collection '{display_destination}'"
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
            Self::NoPreviousCollection => formatter.write_str("No previous collection."),
            Self::MismatchedHref { requested, found } => {
                let display_requested = crate::output::escape_terminal_controls(requested);
                let display_found = crate::output::escape_terminal_controls(found);
                write!(
                    formatter,
                    "Could not access {display_requested} (not WebDAV-enabled?):\n\
                     Unknown resource found at '{display_found}' without WebDAV support"
                )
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
    let uri_path = if path == "-" {
        session
            .previous_path()
            .map(str::to_owned)
            .ok_or(ResourceError::NoPreviousCollection)?
    } else {
        resolve_remote_path(session.current_path(), path, PathKind::Collection)?
    };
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
    let matching_resource = resources.iter().find(|resource| resource.href == uri_path);
    match matching_resource {
        Some(resource) if resource.is_collection => {}
        Some(_) => return Err(ResourceError::NotCollection(uri_path)),
        None => {
            let Some(resource) = resources.first() else {
                return Err(ResourceError::NotCollection(uri_path));
            };
            return Err(ResourceError::MismatchedHref {
                requested: uri_path,
                found: resource.href.clone(),
            });
        }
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
    let mut listing = list_collection_unsorted(session, path, prompter)?;
    listing.resources.sort_by(|left, right| {
        right
            .is_collection
            .cmp(&left.is_collection)
            .then_with(|| left.href.cmp(&right.href))
    });
    Ok(listing)
}

pub(crate) fn list_collection_unsorted(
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
    Ok(CollectionListing {
        path: uri_path,
        resources,
    })
}

/// Reads the resource type at a path when the server returns a DAV response.
#[doc = "# Errors\nReturns `ResourceError` when the request or response is invalid."]
pub fn inspect_resource(
    session: &mut DavSession,
    uri_path: &str,
    prompter: &mut impl CredentialPrompter,
) -> Result<Option<Resource>, ResourceError> {
    let response = session.request_with_headers(
        "PROPFIND",
        uri_path,
        &[("Depth".to_owned(), "0".to_owned())],
        PROPFIND_BODY,
        prompter,
    )?;
    if response.status != 207 {
        return Ok(None);
    }

    let resources = parse_multistatus(&response.body)?;
    let final_path = response
        .final_url
        .as_ref()
        .map_or(uri_path, |url| url.path());
    if let Some(resource) = resources.iter().find(|resource| {
        href_matches_path(&resource.href, uri_path) || href_matches_path(&resource.href, final_path)
    }) {
        return Ok(Some(resource.clone()));
    }
    match resources.first() {
        Some(resource) => Err(ResourceError::MismatchedHref {
            requested: uri_path.to_owned(),
            found: resource.href.clone(),
        }),
        None => Ok(None),
    }
}

/// Creates a remote collection.
#[doc = "# Errors\nReturns `ResourceError` when the request fails."]
pub fn make_collection(
    session: &mut DavSession,
    uri_path: &str,
    prompter: &mut impl CredentialPrompter,
) -> Result<(), ResourceError> {
    perform_resource_operation(session, "MKCOL", uri_path, &[], prompter)
}

/// Deletes a remote resource or collection.
#[doc = "# Errors\nReturns `ResourceError` when the request fails."]
pub fn delete_resource(
    session: &mut DavSession,
    uri_path: &str,
    prompter: &mut impl CredentialPrompter,
) -> Result<(), ResourceError> {
    perform_resource_operation(session, "DELETE", uri_path, &[], prompter)
}

/// Copies a remote resource to a destination path.
#[doc = "# Errors\nReturns `ResourceError` when the request or URL fails."]
pub fn copy_resource(
    session: &mut DavSession,
    source: &str,
    destination: &str,
    overwrite: bool,
    prompter: &mut impl CredentialPrompter,
) -> Result<(), ResourceError> {
    let destination = session.url_for_path(destination)?;
    let headers = vec![
        ("Destination".to_owned(), destination),
        (
            "Overwrite".to_owned(),
            if overwrite { "T" } else { "F" }.to_owned(),
        ),
        ("Depth".to_owned(), "infinity".to_owned()),
    ];
    perform_resource_operation(session, "COPY", source, &headers, prompter)
}

/// Moves a remote resource to a destination path.
#[doc = "# Errors\nReturns `ResourceError` when the request or URL fails."]
pub fn move_resource(
    session: &mut DavSession,
    source: &str,
    destination: &str,
    overwrite: bool,
    prompter: &mut impl CredentialPrompter,
) -> Result<(), ResourceError> {
    let destination = session.url_for_path(destination)?;
    let headers = vec![
        ("Destination".to_owned(), destination),
        (
            "Overwrite".to_owned(),
            if overwrite { "T" } else { "F" }.to_owned(),
        ),
    ];
    perform_resource_operation(session, "MOVE", source, &headers, prompter)
}

fn perform_resource_operation(
    session: &mut DavSession,
    method: &str,
    uri_path: &str,
    headers: &[(String, String)],
    prompter: &mut impl CredentialPrompter,
) -> Result<(), ResourceError> {
    let response = session.request_with_headers(method, uri_path, headers, &[], prompter)?;
    if (200..300).contains(&response.status) {
        if method == "DELETE" {
            session.remove_locks_for_path(uri_path, uri_path.ends_with('/'))?;
        }
        Ok(())
    } else {
        Err(ResourceError::OperationStatus(response.status))
    }
}

fn parse_response(response: Node<'_, '_>) -> Result<Resource, ResourceError> {
    let href = child_named(response, "href")
        .and_then(|node| node.text())
        .ok_or(ResourceError::MissingHref)?
        .to_owned();
    let response_failure = child_named(response, "status")
        .and_then(|node| node.text())
        .and_then(parse_failure_status);
    let properties = response
        .children()
        .filter(|node| is_dav_element(*node, "propstat"))
        .find_map(successful_properties);
    let property_failure = response
        .children()
        .filter(|node| is_dav_element(*node, "propstat"))
        .find_map(required_property_failure);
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
    let is_executable = property_nodes
        .iter()
        .find(|node| is_element(**node, "http://apache.org/dav/props/", "executable"))
        .and_then(Node::text)
        .is_some_and(|value| value.eq_ignore_ascii_case("T"));
    let version_control_state = if property_nodes
        .iter()
        .any(|node| is_dav_element(*node, "checked-in"))
    {
        Some(VersionControlState::CheckedIn)
    } else if property_nodes
        .iter()
        .any(|node| is_dav_element(*node, "checked-out"))
    {
        Some(VersionControlState::CheckedOut)
    } else {
        None
    };
    let last_modified = property_nodes
        .iter()
        .find(|node| is_dav_element(**node, "getlastmodified"))
        .and_then(Node::text)
        .map(str::to_owned);

    Ok(Resource {
        href,
        is_collection,
        size,
        is_executable,
        version_control_state,
        last_modified,
        failure: response_failure.or(property_failure),
    })
}

fn required_property_failure(stat: Node<'_, '_>) -> Option<ResourceFailure> {
    let status = child_named(stat, "status")?.text()?;
    let failure = parse_failure_status(status)?;
    let properties = child_named(stat, "prop")?;
    properties
        .children()
        .any(|property| {
            is_dav_element(property, "getcontentlength")
                || is_dav_element(property, "getlastmodified")
        })
        .then_some(failure)
}

fn parse_failure_status(value: &str) -> Option<ResourceFailure> {
    let mut parts = value.split_whitespace();
    let _version = parts.next();
    let status = parts.next()?.parse::<u16>().ok()?;
    if (200..300).contains(&status) {
        return None;
    }
    Some(ResourceFailure {
        status,
        reason: parts.collect::<Vec<_>>().join(" "),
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

fn href_matches_path(href: &str, path: &str) -> bool {
    href == path || href.trim_end_matches('/') == path.trim_end_matches('/')
}

fn is_dav_element(node: Node<'_, '_>, name: &str) -> bool {
    is_element(node, "DAV:", name)
}

fn is_element(node: Node<'_, '_>, namespace: &str, name: &str) -> bool {
    node.is_element()
        && node.tag_name().namespace() == Some(namespace)
        && node.tag_name().name() == name
}

fn status_reason(status: u16) -> String {
    StatusCode::from_u16(status)
        .ok()
        .and_then(|status| status.canonical_reason().map(str::to_owned))
        .unwrap_or_else(|| "Unknown status".to_owned())
}
