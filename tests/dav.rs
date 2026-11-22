#![expect(clippy::expect_used, reason = "test code")]

use cadaver_rs::dav::{
    path::{PathKind, resolve_remote_path},
    resources::{ResourceError, VersionControlState, parse_multistatus},
    transfer::TransferError,
};

#[test]
fn relative_resource_path_escapes_each_segment() {
    let path = resolve_remote_path("/collection/", "folder one/é.txt", PathKind::Resource)
        .expect("resolve relative path");

    assert_eq!(path, "/collection/folder%20one/%C3%A9.txt");
}

#[test]
fn remote_paths_escape_reserved_native_characters() {
    let path = resolve_remote_path("/", "a%2Fb\\[c]?#", PathKind::Resource)
        .expect("resolve resource path");

    assert_eq!(path, "/a%252Fb%5C%5Bc%5D%3F%23");
}

#[test]
fn remote_path_bidi_markers_are_percent_encoded() {
    let path = resolve_remote_path("/", "report\u{202e}txt", PathKind::Resource)
        .expect("resolve resource path");

    assert_eq!(path, "/report%E2%80%AEtxt");
}

#[test]
fn absolute_collection_path_starts_at_server_root_and_has_trailing_slash() {
    let path = resolve_remote_path("/collection/", "/other directory", PathKind::Collection)
        .expect("resolve absolute path");

    assert_eq!(path, "/other%20directory/");
}

#[test]
fn http_status_errors_escape_bidi_markers_in_paths() {
    let error = TransferError::HttpStatus {
        status: 404,
        path: "/report\u{202e}txt".to_owned(),
        response_size: 0,
    };

    let message = error.to_string();

    assert!(!message.contains('\u{202e}'));
    assert!(message.contains("report\\u{202e}txt"), "{message:?}");
}

#[test]
fn resource_errors_escape_bidi_markers_in_paths() {
    let raw_path = "/collection/\u{202e}";
    let errors = [
        ResourceError::HttpStatus {
            status: 404,
            path: raw_path.to_owned(),
        },
        ResourceError::NotCollection(raw_path.to_owned()),
    ];

    for error in errors {
        let message = error.to_string();

        assert!(!message.contains('\u{202e}'));
        assert!(message.contains("\\u{202e}"));
    }
}

#[test]
fn invalid_size_errors_escape_terminal_controls_and_bidi_markers() {
    let error = ResourceError::InvalidSize("\u{1b}[2J\u{202e}".to_owned());

    let message = error.to_string();

    assert!(!message.as_bytes().contains(&0x1b));
    assert!(!message.contains('\u{202e}'));
    assert!(message.contains("\\u{1b}[2J\\u{202e}"));
}

#[test]
fn multistatus_parser_reads_collection_and_file_metadata() {
    let body = concat!(
        "<D:multistatus xmlns:D='DAV:' xmlns:A='http://apache.org/dav/props/'>",
        "<D:response><D:href>/collection/</D:href>",
        "<D:propstat><D:prop><D:resourcetype><D:collection/>",
        "</D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status>",
        "</D:propstat></D:response>",
        "<D:response><D:href>/collection/readme.txt</D:href>",
        "<D:propstat><D:prop><D:resourcetype/>",
        "<D:getcontentlength>15</D:getcontentlength>",
        "<D:getlastmodified>Tue, 01 Jan 2019 00:00:00 GMT</D:getlastmodified>",
        "<D:checked-out>/collection/readme.txt</D:checked-out>",
        "<A:executable>T</A:executable>",
        "</D:prop><D:status>HTTP/1.1 200 OK</D:status>",
        "</D:propstat></D:response></D:multistatus>"
    );
    let resources = parse_multistatus(body.as_bytes()).expect("parse response");

    assert_eq!(resources.len(), 2);
    let file = resources.get(1).expect("file response");
    assert_eq!(file.href, "/collection/readme.txt");
    assert!(!file.is_collection);
    assert_eq!(file.size, 15);
    assert!(file.is_executable);
    assert_eq!(
        file.version_control_state,
        Some(VersionControlState::CheckedOut)
    );
    assert_eq!(
        file.last_modified.as_deref(),
        Some("Tue, 01 Jan 2019 00:00:00 GMT")
    );
    assert_eq!(file.failure, None);
}

#[test]
fn multistatus_parser_keeps_failed_required_property_status() {
    let body = concat!(
        "<D:multistatus xmlns:D='DAV:'>",
        "<D:response><D:href>/collection/readme.txt</D:href>",
        "<D:propstat><D:prop><D:getcontentlength/></D:prop>",
        "<D:status>HTTP/1.1 403 Forbidden</D:status></D:propstat>",
        "</D:response></D:multistatus>"
    );
    let resources = parse_multistatus(body.as_bytes()).expect("parse response");
    let resource = resources.first().expect("one resource");

    assert_eq!(
        resource
            .failure
            .as_ref()
            .map(|failure| (failure.status, failure.reason.as_str())),
        Some((403, "Forbidden"))
    );
}
