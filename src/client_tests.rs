//! Unit tests of the HTTP path in client.rs: a real exchange with a loopback server, the runtime that is kept, and the
//! pool a Lua state owns.

use std::sync::OnceLock;

use neoc_net::{NetError, TimeLimit};
use tokio::runtime::Runtime;

use crate::client;
use crate::server_tests::{Reply, Server, response};

fn headers() -> Vec<(String, String)> {
    vec![(
        "content-type".to_owned(),
        "application/x-amz-json-1.0".to_owned(),
    )]
}

#[test]
fn posts_the_body_and_reads_the_whole_response() {
    let server =
        Server::start(|_| Reply::Send(response(200, "application/json", b"{\"ok\":true}")));
    let lua = neoc_module::testing::lua();
    let full = client::post(
        &lua,
        format!("{}/", server.endpoint()),
        b"{\"a\":1}".to_vec(),
        headers(),
        5.0,
    )
    .unwrap();
    assert_eq!(
        (full.status, full.body.as_slice()),
        (200, &b"{\"ok\":true}"[..])
    );
    let seen = server.requests();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].request_line, "POST / HTTP/1.1");
    assert_eq!(seen[0].body, b"{\"a\":1}");
    assert_eq!(
        seen[0].header("content-type"),
        Some("application/x-amz-json-1.0")
    );
    assert_eq!(seen[0].header("content-length"), Some("7"));
}

#[test]
fn a_redirect_is_a_response_not_followed() {
    let server = Server::start(|_| {
        Reply::Send(b"HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:9/elsewhere\r\ncontent-length: 4\r\n\r\ngone".to_vec())
    });
    let lua = neoc_module::testing::lua();
    let full = client::post(
        &lua,
        format!("{}/", server.endpoint()),
        Vec::new(),
        headers(),
        5.0,
    )
    .unwrap();
    assert_eq!((full.status, full.body.as_slice()), (302, &b"gone"[..]));
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn one_lua_state_reuses_its_connection_and_another_does_not_share_it() {
    let server = Server::start(|_| Reply::Send(response(200, "application/json", b"{}")));
    let url = format!("{}/", server.endpoint());
    let first = neoc_module::testing::lua();
    for _ in 0..3 {
        client::post(&first, url.clone(), Vec::new(), headers(), 5.0).unwrap();
    }
    assert_eq!(
        server.connections.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    let second = neoc_module::testing::lua();
    client::post(&second, url, Vec::new(), headers(), 5.0).unwrap();
    assert_eq!(
        server.connections.load(std::sync::atomic::Ordering::SeqCst),
        2
    );
}

#[test]
fn a_request_that_passes_its_timeout_is_timed_out() {
    let server = Server::start(|_| Reply::Stall(std::time::Duration::from_secs(5)));
    let lua = neoc_module::testing::lua();
    let started = std::time::Instant::now();
    let error = client::post(
        &lua,
        format!("{}/", server.endpoint()),
        Vec::new(),
        headers(),
        0.3,
    )
    .err()
    .unwrap();
    assert!(
        matches!(
            error,
            NetError::TimedOut {
                limit: TimeLimit::Timeout,
                ..
            }
        ),
        "{error:?}"
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(4));
}

#[test]
fn a_bad_header_or_url_is_refused_before_sending() {
    let lua = neoc_module::testing::lua();
    let bad_header = vec![("bad name".to_owned(), "x".to_owned())];
    let error = client::post(
        &lua,
        "http://127.0.0.1:1/".into(),
        Vec::new(),
        bad_header,
        1.0,
    )
    .err()
    .unwrap();
    assert!(matches!(error, NetError::InvalidInput { .. }), "{error:?}");
    let error = client::post(&lua, "not a url".into(), Vec::new(), headers(), 1.0)
        .err()
        .unwrap();
    assert!(matches!(error, NetError::InvalidUrl { .. }), "{error:?}");
}

#[test]
fn a_runtime_that_cannot_start_is_reported_and_kept() {
    static CELL: OnceLock<Result<Runtime, String>> = OnceLock::new();
    fn refuse() -> std::io::Result<Runtime> {
        Err(std::io::Error::other("no threads"))
    }
    for _ in 0..2 {
        let error = client::started(&CELL, refuse).err().unwrap();
        assert_eq!(
            error.to_string(),
            "the HTTP runtime could not start: no threads"
        );
        assert!(matches!(error, NetError::Other { .. }));
    }
}

#[test]
fn a_pool_that_is_not_userdata_is_an_error_not_a_panic() {
    let lua = neoc_module::testing::lua();
    lua.set_named_registry_value("neoc.aws.client_pool", 1)
        .unwrap();
    let error = client::post(
        &lua,
        "http://127.0.0.1:1/".into(),
        Vec::new(),
        headers(),
        1.0,
    )
    .err()
    .unwrap();
    assert!(matches!(error, NetError::Other { .. }), "{error:?}");
}
