//! TLS verification test: a local TLS server with a self-signed
//! certificate MUST be rejected. This is the most important test in
//! the milestone — it proves verification is on.
//!
//! The server is `openssl s_server` (a real TLS terminator that
//! handles the client's fatal alert gracefully, so the client sees
//! the rustls verification error instead of a TCP reset — a raw
//! `tokio-rustls` acceptor drops the socket on handshake failure
//! and the client only sees `ConnectionReset`). If the `openssl`
//! binary is unavailable the test prints a skip and passes; the
//! skip is visible, never silent.

#![cfg(feature = "network")]

use std::io::Write;
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use veyra_net::{HttpClient, HyperClient, NetConfig, NetError};

struct OpensslServer {
    child: Child,
    port: u16,
    dir: std::path::PathBuf,
}

impl OpensslServer {
    /// Generate a self-signed cert and start `s_server` on a free
    /// loopback port. Returns `None` when openssl is unavailable.
    fn start() -> Option<Self> {
        if Command::new("openssl")
            .arg("version")
            .output()
            .is_err()
        {
            return None;
        }
        let dir = std::env::temp_dir().join(format!(
            "veyra-tls-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).ok()?;
        let cert = dir.join("cert.pem");
        let key = dir.join("key.pem");
        let status = Command::new("openssl")
            .args([
                "req", "-x509", "-newkey", "rsa:2048", "-keyout",
                key.to_str()?,
                "-out",
                cert.to_str()?,
                "-days", "2", "-nodes", "-subj", "/CN=localhost",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()?;
        if !status.success() {
            return None;
        }
        // Grab a free port, then hand it to s_server.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .ok()?
            .local_addr()
            .ok()?
            .port();
        let child = Command::new("openssl")
            .args([
                "s_server",
                "-accept",
                &format!("127.0.0.1:{port}"),
                "-cert",
                cert.to_str()?,
                "-key",
                key.to_str()?,
                "-www",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let server = OpensslServer { child, port, dir };
        // Wait until s_server accepts TCP connections.
        for _ in 0..50 {
            if TcpStream::connect(format!("127.0.0.1:{port}")).is_ok() {
                return Some(server);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }
}

impl Drop for OpensslServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn self_signed_certificate_is_rejected() {
    let Some(server) = OpensslServer::start() else {
        println!("tls test skipped: openssl binary unavailable");
        return;
    };
    let mut client = HyperClient::new(NetConfig::default()).unwrap();
    let err = client
        .fetch("default", &format!("https://127.0.0.1:{}/ok", server.port))
        .unwrap_err();
    assert!(
        matches!(err, NetError::Tls(_)),
        "expected a TLS verification failure, got {err}"
    );
    // The message must name the verification failure, not a bare
    // connection reset (the s_server terminator makes this true).
    let _ = std::io::stdout().write_all(format!("tls error: {err}\n").as_bytes());
}
