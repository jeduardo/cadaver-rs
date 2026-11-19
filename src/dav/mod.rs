/// Remote path pattern matching.
pub mod glob;
/// `WebDAV` locks.
pub(crate) mod locks;
/// `WebDAV` path conversion.
pub mod path;
/// `WebDAV` properties.
pub(crate) mod properties;
/// `WebDAV` navigation and collection listing.
pub mod resources;
/// `WebDAV` SEARCH requests and responses.
pub(crate) mod search;
/// `WebDAV` file transfers.
pub mod transfer;
/// `WebDAV` version reports and operations.
pub(crate) mod versioning;
