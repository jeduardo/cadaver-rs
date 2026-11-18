use std::io::{self, Write};

use percent_encoding::percent_decode_str;

use crate::dav::resources::{CollectionListing, Resource};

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

pub(crate) fn collection_listing_text(listing: &CollectionListing) -> String {
    let path = escape_terminal_controls(&listing.path);
    let mut text = format!("Listing collection `{path}': succeeded.\n");
    for resource in &listing.resources {
        text.push_str(&resource_listing_line(resource));
    }
    text
}

fn resource_listing_line(resource: &Resource) -> String {
    let kind = if resource.is_collection { "Coll:" } else { "" };
    let href = resource.href.trim_end_matches('/');
    let decoded_name = percent_decode_str(href).decode_utf8_lossy();
    let name = decoded_name.rsplit('/').next().unwrap_or("").to_owned();
    let name = escape_terminal_controls(&name);
    let modified = resource.last_modified.as_deref().map_or_else(
        || "  (unknown) ".to_owned(),
        |value| escape_terminal_controls(&format_listing_time(value)),
    );
    format!(
        "{:>5} {}{}{:<29} {:>10}  {}\n",
        kind, ' ', ' ', name, resource.size, modified
    )
}

fn format_listing_time(value: &str) -> String {
    let mut fields = value.split_whitespace().skip(1);
    let Some(day) = fields.next().and_then(|day| day.parse::<u32>().ok()) else {
        return "???".to_owned();
    };
    let Some(month) = fields.next() else {
        return "???".to_owned();
    };
    let Some(year) = fields.next() else {
        return "???".to_owned();
    };
    format!("{month} {day:>2}  {year}")
}

pub(crate) fn escape_terminal_controls(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        if character.is_control()
            || matches!(
                character,
                '\u{061c}'
                    | '\u{200e}'
                    | '\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
            )
        {
            escaped.extend(character.escape_default());
        } else {
            escaped.push(character);
        }
    }
    escaped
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
    use super::collection_listing_text;
    use crate::dav::resources::{CollectionListing, Resource};

    #[test]
    fn collection_listing_escapes_terminal_controls_and_bidi_markers() {
        let listing = CollectionListing {
            path: "/".to_owned(),
            resources: vec![Resource {
                href: "/name%1b[31m%e2%80%ae.file".to_owned(),
                is_collection: false,
                size: 0,
                last_modified: None,
            }],
        };

        let text = collection_listing_text(&listing);

        assert!(!text.contains('\u{1b}'));
        assert!(!text.contains('\u{202e}'));
        assert!(text.contains("name\\u{1b}[31m\\u{202e}.file"));
    }
}
