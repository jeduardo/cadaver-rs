use std::error::Error;
use std::fmt::{self, Display, Formatter};

use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};

const PATH_SEGMENT_ENCODE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'|')
    .add(b'`')
    .add(b'{')
    .add(b'}');

/// Selects whether the resolved path names a resource or collection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PathKind {
    /// A resource path.
    Resource,
    /// A collection path, which ends in a slash.
    Collection,
}

/// Reports an invalid current collection path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PathError {
    /// The current path is not an absolute URI path.
    InvalidCurrentPath,
}

impl Display for PathError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCurrentPath => formatter.write_str("Current collection path is invalid"),
        }
    }
}

impl Error for PathError {}

/// Decodes one escaped URI path or segment for local display.
#[must_use]
pub fn native_path_from_uri(uri_path: &str) -> String {
    percent_encoding::percent_decode_str(uri_path)
        .decode_utf8_lossy()
        .into_owned()
}

/// Resolves a native path against the active collection and escapes its parts.
#[doc = "# Errors\nReturns `PathError` when the current path is not absolute."]
pub fn resolve_remote_path(
    current: &str,
    input: &str,
    kind: PathKind,
) -> Result<String, PathError> {
    if !current.starts_with('/') {
        return Err(PathError::InvalidCurrentPath);
    }

    let absolute = input.starts_with('/');
    let trailing_slash = input.ends_with('/');
    let mut segments = if absolute {
        Vec::new()
    } else {
        current
            .split('/')
            .filter(|segment| !segment.is_empty())
            .map(str::to_owned)
            .collect()
    };

    for segment in input.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                let remaining = segments.len().saturating_sub(1);
                segments.truncate(remaining);
            }
            segment => {
                segments.push(utf8_percent_encode(segment, PATH_SEGMENT_ENCODE_SET).to_string());
            }
        }
    }

    let mut path = String::from("/");
    path.push_str(&segments.join("/"));
    if (matches!(kind, PathKind::Collection) || trailing_slash) && !path.ends_with('/') {
        path.push('/');
    }
    Ok(path)
}
