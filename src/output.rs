use std::io::{self, Write};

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
