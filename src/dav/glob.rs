use crate::{
    dav::{
        path::native_path_from_uri,
        resources::{ResourceError, list_collection},
    },
    session::{DavSession, SessionError},
    terminal::CredentialPrompter,
};

/// Results and diagnostics from expanding a remote pattern.
#[derive(Debug, Eq, PartialEq)]
pub struct RemoteGlobExpansion {
    pub matches: Vec<String>,
    pub error: Option<String>,
}

/// Expands a pattern against the contents of its remote parent collection.
pub fn expand_remote_glob(
    session: &mut DavSession,
    pattern: &str,
    prompter: &mut impl CredentialPrompter,
) -> RemoteGlobExpansion {
    let collection_only = pattern.ends_with('/');
    let pattern = if let Some(pattern) = pattern.strip_suffix('/') {
        pattern
    } else {
        pattern
    };
    let (directory, name_pattern) = if let Some(parts) = pattern.rsplit_once('/') {
        parts
    } else {
        ("", pattern)
    };
    if directory
        .chars()
        .any(|character| matches!(character, '*' | '?' | '['))
    {
        return RemoteGlobExpansion {
            matches: Vec::new(),
            error: None,
        };
    }
    let directory_argument = if directory.is_empty() {
        None
    } else {
        Some(directory)
    };
    let listing = match list_collection(session, directory_argument, prompter) {
        Ok(listing) => listing,
        Err(ResourceError::Session(SessionError::AuthenticationRejected { .. })) => {
            return RemoteGlobExpansion {
                matches: Vec::new(),
                error: Some(glob_error_with_reason(directory, "Permission denied")),
            };
        }
        Err(_) => {
            return RemoteGlobExpansion {
                matches: Vec::new(),
                error: Some(glob_error(directory)),
            };
        }
    };
    let mut matches = Vec::new();

    for resource in listing.resources {
        let Some(relative_href) = resource.href.strip_prefix(&listing.path) else {
            continue;
        };
        let encoded_name = relative_href.trim_end_matches('/');
        if encoded_name.is_empty() || encoded_name.contains('/') {
            continue;
        }
        if collection_only && !resource.is_collection {
            continue;
        }
        let name = native_path_from_uri(encoded_name);
        if !wildcard_matches(name_pattern, &name) {
            continue;
        }
        let mut matched_path = if directory.is_empty() {
            name
        } else {
            format!("{directory}/{name}")
        };
        if resource.is_collection {
            matched_path.push('/');
        }
        matches.push(matched_path);
    }

    RemoteGlobExpansion {
        matches,
        error: None,
    }
}

fn glob_error(directory: &str) -> String {
    glob_error_with_reason(directory, "No such file or directory")
}

fn glob_error_with_reason(directory: &str, reason: &str) -> String {
    let directory = crate::output::escape_terminal_controls(directory);
    format!("Error on {directory}: {reason}")
}

fn wildcard_matches(pattern: &str, value: &str) -> bool {
    let value: Vec<char> = value.chars().collect();
    let mut matched = vec![false; value.len().saturating_add(1)];
    if let Some(first) = matched.first_mut() {
        *first = true;
    }

    for pattern_character in pattern.chars() {
        let mut next = vec![false; value.len().saturating_add(1)];
        if pattern_character == '*' {
            let mut any_prefix_matched = false;
            for (position, prefix_matched) in matched.into_iter().enumerate() {
                any_prefix_matched |= prefix_matched;
                if let Some(slot) = next.get_mut(position) {
                    *slot = any_prefix_matched;
                }
            }
        } else {
            for (position, value_character) in value.iter().enumerate() {
                if (pattern_character == '?' || pattern_character == *value_character)
                    && matched.get(position).is_some_and(|is_matched| *is_matched)
                    && let Some(slot) = next.get_mut(position.saturating_add(1))
                {
                    *slot = true;
                }
            }
        }
        matched = next;
    }

    matched.last().is_some_and(|is_matched| *is_matched)
}

#[cfg(test)]
mod tests {
    use super::wildcard_matches;

    #[test]
    fn wildcard_matching_supports_any_sequence_and_single_characters() {
        assert!(wildcard_matches("*.txt", "readme.txt"));
        assert!(wildcard_matches("file-??.txt", "file-01.txt"));
        assert!(!wildcard_matches("*.txt", "readme.md"));
    }
}
