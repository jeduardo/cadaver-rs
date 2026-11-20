use std::io::{self, Write};

use time::{Duration, Month, OffsetDateTime, UtcOffset, format_description::well_known::Rfc2822};

use crate::dav::{
    locks::{Lock, LockDepth, LockScope, LockTimeout},
    path::native_path_from_uri,
    resources::{CollectionListing, Resource, VersionControlState},
};

pub(crate) const HELP_TEXT: &str = concat!(
    "Usage: cadaver [OPTIONS] URL\n",
    "  URL must be an absolute URI using the http: or https: scheme.\n",
    "Options:\n",
    "  -t, --tolerant            Allow cd/open into non-WebDAV enabled collection.\n",
    "  -r, --rcfile=FILE         Read script from FILE instead of ~/.cadaverrc.\n",
    "  -p, --proxy=PROXY[:PORT]  Use proxy host PROXY and optional proxy port PORT.\n",
    "  -V, --version             Display version information.\n",
    "  -h, --help                Display this help message.\n",
    "Please send bug reports and feature requests via ",
    "<https://github.com/notroj/cadaver>\n",
);

pub(crate) const COMMANDS_HELP_TEXT: &str = concat!(
    "Available commands: \n",
    " ls         cd         pwd        put        get        resumeget  mget       \n",
    " mput       edit       head       less       mkcol      cat        delete     \n",
    " rmcol      copy       move       rename     lock       unlock     discover   \n",
    " steal      showlocks  version    checkin    checkout   uncheckout history    \n",
    " label      propnames  chexec     propget    propdel    propset    search     \n",
    " set        open       close      echo       quit       unset      lcd        \n",
    " lls        lpwd       logout     help       describe   about      \r",
    "Aliases: rm=delete, mkdir=mkcol, mv=move, cp=copy, more=less, ",
    "quit=exit=bye\n",
);

#[cfg(feature = "readline")]
pub(crate) const VERSION_TEXT: &str = concat!(
    "cadaver 0.28\n",
    "neon 0.36.0: Bundled build, IPv6, libxml 2.9.14, ",
    "OpenSSL 3.0.22 25 Aug 2026 (thread-safe).\n",
    "readline 8.2\n",
);

#[cfg(not(feature = "readline"))]
pub(crate) const VERSION_TEXT: &str = concat!(
    "cadaver 0.28\n",
    "neon 0.36.0: Bundled build, IPv6, libxml 2.9.14, ",
    "OpenSSL 3.0.22 25 Aug 2026 (thread-safe).\n",
);

pub(crate) fn lock_text(lock: &Lock) -> String {
    let token = escape_terminal_controls(&lock.token);
    let root = escape_terminal_controls(&lock.root);
    let depth = match lock.depth {
        LockDepth::Zero => "0",
        LockDepth::Infinite => "infinity",
    };
    let scope = match lock.scope {
        LockScope::Exclusive => "exclusive",
        LockScope::Shared => "shared",
    };
    let timeout = match lock.timeout {
        Some(LockTimeout::Infinite) => "infinite".to_owned(),
        Some(LockTimeout::Seconds(seconds)) => format!("{seconds} seconds"),
        Some(LockTimeout::Invalid) | None => "invalid".to_owned(),
    };
    let owner = lock
        .owner
        .as_deref()
        .map_or_else(|| "(none)".to_owned(), escape_terminal_controls);
    format!(
        "Lock token <{token}>:\n  Depth {depth} on `{root}'\n  Scope: {scope}  Type: write  Timeout: {timeout}\n  Owner: {owner}\n"
    )
}

pub(crate) fn property_name(namespace: &str, name: &str) -> String {
    escape_terminal_controls(&format!("{namespace}{name}"))
}

pub(crate) fn collection_listing_text(listing: &CollectionListing) -> String {
    let path = escape_terminal_controls(&listing.path);
    if listing.resources.is_empty() {
        return format!("Listing collection `{path}': collection is empty.\n");
    }
    let mut text = format!("Listing collection `{path}': succeeded.\n");
    for resource in &listing.resources {
        text.push_str(&resource_listing_line(resource));
    }
    text
}

fn resource_listing_line(resource: &Resource) -> String {
    let kind = if resource.is_collection { "Coll:" } else { "" };
    let vcr_char = match resource.version_control_state {
        Some(VersionControlState::CheckedIn) => '>',
        Some(VersionControlState::CheckedOut) => '<',
        None => ' ',
    };
    let exec_char = if resource.is_executable { '*' } else { ' ' };
    let href = resource.href.trim_end_matches('/');
    let encoded_name = href.rsplit('/').next().unwrap_or("");
    let decoded_name = native_path_from_uri(encoded_name);
    let name = escape_terminal_controls(&decoded_name);
    if let Some(failure) = &resource.failure {
        let reason = escape_terminal_controls(&failure.reason);
        return format!("Error: {name:<30} {} {reason}\n", failure.status);
    }
    let modified = resource.last_modified.as_deref().map_or_else(
        || "  (unknown) ".to_owned(),
        |value| escape_terminal_controls(&format_listing_time(value)),
    );
    format!(
        "{:>5} {}{}{:<29} {:>10}  {}\n",
        kind, vcr_char, exec_char, name, resource.size, modified
    )
}

pub(crate) fn search_result_time(value: Option<&str>) -> String {
    value.map_or_else(|| "  (unknown) ".to_owned(), format_listing_time)
}

fn format_listing_time(value: &str) -> String {
    let Ok(modified) = OffsetDateTime::parse(value, &Rfc2822) else {
        return "  (unknown) ".to_owned();
    };
    let Ok(local_offset) = UtcOffset::local_offset_at(modified) else {
        return "???".to_owned();
    };
    let local_time = modified.to_offset(local_offset);
    let elapsed_seconds = OffsetDateTime::now_utc()
        .unix_timestamp()
        .checked_sub(modified.unix_timestamp());
    let show_year = elapsed_seconds.is_none_or(|elapsed| {
        elapsed > Duration::days(180).whole_seconds()
            || elapsed < Duration::hours(-1).whole_seconds()
    });
    let month = month_abbreviation(local_time.month());

    if show_year {
        format!("{month} {:>2}  {}", local_time.day(), local_time.year())
    } else {
        format!(
            "{month} {:>2} {:02}:{:02}",
            local_time.day(),
            local_time.hour(),
            local_time.minute()
        )
    }
}

fn month_abbreviation(month: Month) -> &'static str {
    match month {
        Month::January => "Jan",
        Month::February => "Feb",
        Month::March => "Mar",
        Month::April => "Apr",
        Month::May => "May",
        Month::June => "Jun",
        Month::July => "Jul",
        Month::August => "Aug",
        Month::September => "Sep",
        Month::October => "Oct",
        Month::November => "Nov",
        Month::December => "Dec",
    }
}

pub(crate) fn escape_terminal_controls(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        if is_terminal_control(character) {
            escaped.extend(character.escape_default());
        } else {
            escaped.push(character);
        }
    }
    escaped
}

pub(crate) fn escape_terminal_content(value: &[u8]) -> String {
    let value = String::from_utf8_lossy(value);
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        if matches!(character, '\n' | '\t') {
            escaped.push(character);
        } else if is_terminal_control(character) {
            escaped.extend(character.escape_default());
        } else {
            escaped.push(character);
        }
    }
    escaped
}

fn is_terminal_control(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{061c}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
        )
}

pub(crate) fn write_stdout(text: &str) -> io::Result<()> {
    let stdout = io::stdout();
    let mut handle = stdout.lock();
    handle.write_all(text.as_bytes())
}

pub(crate) fn write_stderr(text: &str) -> io::Result<()> {
    let stderr = io::stderr();
    let mut handle = stderr.lock();
    handle.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::{collection_listing_text, escape_terminal_content, format_listing_time};
    use crate::dav::resources::{CollectionListing, Resource};

    #[test]
    fn terminal_content_keeps_line_breaks_and_escapes_controls() {
        assert_eq!(
            "row 1\n\trow 2\\r\\u{1b}[2J\\u{202e}",
            escape_terminal_content("row 1\n\trow 2\r\u{1b}[2J\u{202e}".as_bytes())
        );
    }

    #[test]
    fn collection_listing_decodes_the_final_native_path_component() {
        let listing = CollectionListing {
            path: "/collection/".to_owned(),
            resources: vec![Resource {
                href: "/collection/name%2Fpart".to_owned(),
                is_collection: false,
                size: 0,
                is_executable: false,
                version_control_state: None,
                last_modified: None,
                failure: None,
            }],
        };

        let text = collection_listing_text(&listing);

        assert!(text.contains("name/part"));
    }

    #[test]
    fn empty_collection_listing_uses_the_empty_message() {
        let listing = CollectionListing {
            path: "/empty/".to_owned(),
            resources: Vec::new(),
        };

        assert_eq!(
            "Listing collection `/empty/': collection is empty.\n",
            collection_listing_text(&listing)
        );
    }

    #[test]
    fn invalid_last_modified_uses_the_unknown_timestamp_label() {
        assert_eq!("  (unknown) ", format_listing_time("not a timestamp"));
    }

    #[test]
    fn collection_listing_escapes_terminal_controls_and_bidi_markers() {
        let listing = CollectionListing {
            path: "/".to_owned(),
            resources: vec![Resource {
                href: "/name%1b[31m%e2%80%ae.file".to_owned(),
                is_collection: false,
                size: 0,
                is_executable: false,
                version_control_state: None,
                last_modified: None,
                failure: None,
            }],
        };

        let text = collection_listing_text(&listing);

        assert!(!text.contains('\u{1b}'));
        assert!(!text.contains('\u{202e}'));
        assert!(text.contains("name\\u{1b}[31m\\u{202e}.file"));
    }
}
