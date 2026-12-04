#![expect(clippy::expect_used, reason = "test code")]
#![expect(clippy::indexing_slicing, reason = "test request buffer")]
#![expect(clippy::panic, reason = "test server thread failure")]

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    process::{Command, Stdio},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

fn options_server() -> (SocketAddr, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
    let address = listener.local_addr().expect("get test server address");
    listener
        .set_nonblocking(true)
        .expect("set nonblocking listener");
    let server = thread::spawn(move || serve_initial_requests(&listener));
    (address, server)
}

fn serve_initial_requests(listener: &TcpListener) {
    let Some(deadline) = Instant::now().checked_add(Duration::from_secs(3)) else {
        return;
    };

    for _request_number in 0..2 {
        let stream = loop {
            if Instant::now() >= deadline {
                return;
            }
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("accept test request: {error}"),
            }
        };
        respond_to_request(stream);
    }
}

fn respond_to_request(mut stream: TcpStream) {
    stream
        .set_nonblocking(false)
        .expect("set accepted stream blocking");
    let mut request = [0_u8; 1024];
    let request_length = stream.read(&mut request).expect("read request");
    let status = if request[..request_length].starts_with(b"PROPFIND ") {
        b"207 Multi-Status".as_slice()
    } else {
        b"200 OK".as_slice()
    };
    stream
        .write_all(b"HTTP/1.1 ")
        .expect("write response status");
    stream.write_all(status).expect("write response status");
    stream
        .write_all(b"\r\nDAV: 1\r\nContent-Length: 0\r\n")
        .expect("write response headers");
    stream
        .write_all(b"Connection: close\r\n\r\n")
        .expect("finish response");
}

#[test]
fn startup_url_connects_and_selects_the_connected_prompt() {
    let (address, server) = options_server();
    let output = Command::new(env!("CARGO_BIN_EXE_cadaver-rs"))
        .arg(format!("http://{address}/"))
        .env("HOME", "/tmp/cadaver-rust-session-test-home")
        .stdin(Stdio::null())
        .output()
        .expect("run cadaver");
    server.join().expect("join test server");

    assert!(output.status.success());
    assert!(
        output
            .stdout
            .windows(b"dav:/> ".len())
            .any(|window| window == b"dav:/> "),
        "expected connected prompt, got {:?}",
        String::from_utf8_lossy(&output.stdout)
    );
}
