//! Unit tests of the API in lib.rs, run with Luau embedded (`cargo test --lib --no-default-features`); kept out of
//! lib.rs so that coverage measures the module, not its tests. `neoc_module::module!` adds the declarations and
//! doc-example tests. HTTP goes to the loopback server of server_tests.rs; nothing leaves the process.

use std::sync::atomic::Ordering;
use std::time::Duration;

use neoc_module::mlua::prelude::*;
use neoc_net::NetError;

use crate::api::{AwsError, TimeLimit};
use crate::server_tests::{Reply, Server, closed_port, response};

const BODY: &str = r#"{"TableName":"bench","Key":{"id":{"S":"one"}}}"#;
const ITEM: &[u8] =
    br#"{"Item":{"id":{"S":"one"},"n":{"N":"1"}},"list":[],"empty":{},"gone":null}"#;

/// A Lua state with the module as the global `aws`, and `cfg(endpoint)` for a working config.
fn lua() -> Lua {
    let lua = neoc_module::testing::lua();
    let exports = crate::aws(&lua).unwrap();
    lua.globals().set("aws", exports).unwrap();
    lua.load(
        r#"function cfg(endpoint, extra)
            local c = { endpoint = endpoint, region = "us-east-1", access_key = "test", secret_key = "test", timeout = 5 }
            for k, v in pairs(extra or {}) do c[k] = v end
            return c
        end"#,
    )
    .exec()
    .unwrap();
    lua
}

/// The kind and message of the typed error `code` raises.
fn raised(lua: &Lua, code: &str) -> (String, String) {
    lua.load(format!(
        r#"local ok, caught = pcall(function() {code} end)
        assert(not ok, "the call did not raise")
        local err = aws.error_of(caught)
        assert(err ~= nil, "not a typed error: " .. tostring(caught))
        return err.kind, err.message"#
    ))
    .eval()
    .unwrap()
}

fn json_server() -> Server {
    Server::start(|_| Reply::Send(response(200, "application/x-amz-json-1.0", ITEM)))
}

#[test]
fn signs_every_botocore_fixture() {
    let lua = lua();
    let file: serde_json::Value =
        serde_json::from_str(include_str!("../tests/fixtures/botocore-sigv4.json")).unwrap();
    let sign: LuaFunction = lua
        .globals()
        .get::<LuaTable>("aws")
        .unwrap()
        .get("sign_json")
        .unwrap();
    for case in file["cases"].as_array().unwrap() {
        let text = |key: &str| case[key].as_str().unwrap().to_owned();
        let config = lua.create_table().unwrap();
        for key in [
            "endpoint",
            "region",
            "access_key",
            "secret_key",
            "content_type",
        ] {
            config.set(key, text(key)).unwrap();
        }
        if let Some(token) = case["session_token"].as_str() {
            config.set("session_token", token).unwrap();
        }
        let headers: LuaTable = sign
            .call((
                config,
                text("service"),
                text("target"),
                text("body"),
                text("timestamp"),
            ))
            .unwrap();
        assert_eq!(
            headers.get::<String>("authorization").unwrap(),
            text("authorization"),
            "{}",
            text("name")
        );
        assert_eq!(
            headers.get::<String>("x-amz-date").unwrap(),
            text("timestamp")
        );
        assert_eq!(
            headers.get::<String>("x-amz-target").unwrap(),
            text("target")
        );
        assert_eq!(
            headers.get::<String>("content-type").unwrap(),
            text("content_type")
        );
        assert_eq!(
            headers
                .get::<Option<String>>("x-amz-security-token")
                .unwrap()
                .as_deref(),
            case["session_token"].as_str()
        );
        assert_eq!(
            headers.pairs::<String, String>().count(),
            4 + usize::from(!case["session_token"].is_null())
        );
    }
}

#[test]
fn the_content_type_defaults_to_json_1_0() {
    let lua = lua();
    let (content_type, auth): (String, String) = lua
        .load(format!(
            r#"local h = aws.sign_json(cfg("http://localstack:4566"), "dynamodb", "DynamoDB_20120810.GetItem", '{BODY}', "20261204T010203Z")
            return h["content-type"], h.authorization"#
        ))
        .eval()
        .unwrap();
    assert_eq!(content_type, "application/x-amz-json-1.0");
    assert!(
        auth.contains("Signature=953dfb215d9cebe12e3ac1813de2ed7e8a6eda4073abccd2dfa3dd6ce1d6765b"),
        "{auth}"
    );
}

#[test]
fn a_buffer_body_signs_like_the_same_text() {
    let lua = lua();
    let same: bool = lua
        .load(format!(
            r#"local c = cfg("http://localstack:4566")
            local a = aws.sign_json(c, "dynamodb", "T", '{BODY}', "20261204T010203Z")
            local b = aws.sign_json(c, "dynamodb", "T", buffer.fromstring('{BODY}'), "20261204T010203Z")
            return a.authorization == b.authorization"#
        ))
        .eval()
        .unwrap();
    assert!(same);
}

#[test]
fn refuses_what_it_cannot_sign() {
    let lua = lua();
    let sign = |config: &str, service: &str, target: &str, timestamp: &str| {
        raised(
            &lua,
            &format!(
                r#"return aws.sign_json(cfg("http://localstack:4566", {config}), "{service}", "{target}", "{{}}", "{timestamp}")"#
            ),
        )
    };
    let ts = "20261204T010203Z";
    for (config, service, target, timestamp, reason) in [
        (
            r#"{ endpoint = "ftp://x" }"#,
            "dynamodb",
            "T",
            ts,
            "HTTP(S) endpoint",
        ),
        (
            r#"{ endpoint = "http://host/path" }"#,
            "dynamodb",
            "T",
            ts,
            "without a path",
        ),
        (
            r#"{ endpoint = "" }"#,
            "dynamodb",
            "T",
            ts,
            "HTTP(S) endpoint",
        ),
        (r#"{ region = "" }"#, "dynamodb", "T", ts, "region must be"),
        (
            r#"{ region = "us/east" }"#,
            "dynamodb",
            "T",
            ts,
            "region must be",
        ),
        (
            r#"{ access_key = "a b" }"#,
            "dynamodb",
            "T",
            ts,
            "access_key must be",
        ),
        ("{}", "", "T", ts, "service must be"),
        ("{}", "dyna/mo", "T", ts, "service must be"),
        ("{}", "dynamodb", "", ts, "target must not be empty"),
        ("{}", "dynamodb", "a\\nb", ts, "target must not"),
        (
            r#"{ content_type = "" }"#,
            "dynamodb",
            "T",
            ts,
            "content_type must not",
        ),
        (
            r#"{ content_type = "a\r\nb: c" }"#,
            "dynamodb",
            "T",
            ts,
            "content_type must not",
        ),
        (
            r#"{ session_token = "x\r\ny" }"#,
            "dynamodb",
            "T",
            ts,
            "session_token must not",
        ),
        ("{ timeout = 0 }", "dynamodb", "T", ts, "timeout must be"),
        ("{ timeout = -1 }", "dynamodb", "T", ts, "timeout must be"),
        (
            "{ timeout = 0 / 0 }",
            "dynamodb",
            "T",
            ts,
            "timeout must be",
        ),
        (
            "{ timeout = math.huge }",
            "dynamodb",
            "T",
            ts,
            "timeout must be",
        ),
        ("{}", "dynamodb", "T", "", "timestamp must look like"),
        (
            "{}",
            "dynamodb",
            "T",
            "2026-12-04T01:02:03Z",
            "timestamp must look like",
        ),
    ] {
        let (kind, message) = sign(config, service, target, timestamp);
        assert_eq!(
            kind, "invalid_input",
            "{config} {service} {target} {timestamp}"
        );
        assert!(
            message.contains(reason),
            "{message} should mention {reason}"
        );
    }
}

#[test]
fn a_mistaken_call_is_a_wrong_argument_not_a_typed_error() {
    let lua = lua();
    for (code, reason) in [
        (
            r#"aws.sign_json({ endpoint = "http://h", region = "r", access_key = "a", secret_key = "s", acces_key = "typo" }, "d", "t", "{}", "20261204T010203Z")"#,
            "acces_key",
        ),
        (
            r#"aws.sign_json({ endpoint = "http://h", region = "r", access_key = "a" }, "d", "t", "{}", "20261204T010203Z")"#,
            "secret_key",
        ),
        (
            r#"aws.sign_json({ endpoint = "http://h", region = "r", access_key = "a", secret_key = 7 }, "d", "t", "{}", "20261204T010203Z")"#,
            "secret_key",
        ),
        (
            r#"aws.sign_json(cfg("http://h"), "d", "t", 42, "20261204T010203Z")"#,
            "argument #4",
        ),
        (
            r#"aws.request_json("http://h", "d", "t", "{}")"#,
            "argument #1",
        ),
        (r#"aws.dynamodb_get_item(cfg("http://h"))"#, "argument #2"),
        (
            r#"aws.sign_json(cfg("http://h", { session_token = "caf\xe9" }), "d", "t", "{}", "20261204T010203Z")"#,
            "expected a string",
        ),
    ] {
        let (ok, message): (bool, String) = lua
            .load(format!(
                r#"local ok, e = pcall(function() return {code} end)
                if type(e) ~= "string" then e = tostring(e) end
                return ok, e"#
            ))
            .eval()
            .unwrap();
        assert!(!ok && message.contains(reason), "{code}: {message}");
        let typed: bool = lua
            .load(format!(
                r#"local ok, e = pcall(function() return {code} end) return aws.error_of(e) ~= nil"#
            ))
            .eval()
            .unwrap();
        assert!(!typed, "{code}");
    }
}

#[test]
fn a_2xx_answer_is_the_reply_and_the_status() {
    let server = json_server();
    let lua = lua();
    let (item, item_type, list_type, status, text, null): (String, String, String, i64, Option<String>, bool) = lua
        .load(format!(
            r#"local reply, status, text = aws.dynamodb_get_item(cfg("{}"), '{BODY}')
            assert(getmetatable(reply.list) ~= nil and next(reply.list) == nil, "an empty array stays an array")
            return reply.Item.id.S, type(reply.Item), type(reply.list), status, text, reply.gone == aws.null"#,
            server.endpoint()
        ))
        .eval()
        .unwrap();
    assert_eq!(
        (
            item.as_str(),
            item_type.as_str(),
            list_type.as_str(),
            status,
            text,
            null
        ),
        ("one", "table", "table", 200, None, true)
    );
    let seen = server.requests();
    assert_eq!(seen.len(), 1);
    let request = &seen[0];
    assert_eq!(request.request_line, "POST / HTTP/1.1");
    assert_eq!(request.body, BODY.as_bytes());
    assert_eq!(
        request.header("x-amz-target"),
        Some("DynamoDB_20120810.GetItem")
    );
    assert_eq!(
        request.header("content-type"),
        Some("application/x-amz-json-1.0")
    );
    assert_eq!(
        request.header("host"),
        Some(format!("127.0.0.1:{}", server.port).as_str())
    );
    assert_eq!(request.header("x-amz-security-token"), None);
    assert!(
        request
            .header("authorization")
            .unwrap()
            .starts_with("AWS4-HMAC-SHA256 Credential=test/")
    );
}

#[test]
fn the_request_is_signed_with_the_time_it_is_sent_and_checks_out() {
    let server = json_server();
    let lua = lua();
    lua.load(format!(
        r#"assert(aws.request_json(cfg("{}", {{ session_token = "opaque-session", content_type = "application/x-amz-json-1.1" }}), "sqs", "AmazonSQS.ListQueues", "{{}}"))"#,
        server.endpoint()
    ))
    .exec()
    .unwrap();
    let request = &server.requests()[0];
    let date = request.header("x-amz-date").unwrap();
    assert!(crate::sigv4::is_timestamp(date), "{date}");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert!(
        crate::sigv4::timestamp(now - 30).as_str() <= date
            && date <= crate::sigv4::timestamp(now + 1).as_str(),
        "{date}"
    );
    // what was sent is what sign_json says for that time, with the host added
    let signed = |name: &str| request.header(name).map(str::to_owned);
    let expected = crate::sigv4::authorization(&crate::sigv4::Request {
        access_key: "test",
        secret_key: "test",
        session_token: Some("opaque-session"),
        region: "us-east-1",
        service: "sqs",
        target: "AmazonSQS.ListQueues",
        content_type: "application/x-amz-json-1.1",
        host: &format!("127.0.0.1:{}", server.port),
        timestamp: date,
        body: b"{}",
    });
    assert_eq!(signed("authorization"), Some(expected));
    assert_eq!(
        signed("x-amz-security-token").as_deref(),
        Some("opaque-session")
    );
    assert_eq!(
        signed("content-type").as_deref(),
        Some("application/x-amz-json-1.1")
    );
    assert_eq!(
        signed("x-amz-target").as_deref(),
        Some("AmazonSQS.ListQueues")
    );
}

#[test]
fn another_status_is_nil_the_status_and_the_text() {
    let lua = lua();
    for (status, body) in [
        (
            400,
            &br#"{"__type":"ValidationException","message":"bad"}"#[..],
        ),
        (500, b""),
        (302, b"moved"),
        (404, b"gone"),
        (503, b"later"),
    ] {
        let server = Server::start(move |_| Reply::Send(response(status, "text/plain", body)));
        let (reply, got, text): (Option<LuaValue>, i64, LuaString) = lua
            .load(format!(
                r#"return aws.request_json(cfg("{}"), "dynamodb", "T", "{{}}")"#,
                server.endpoint()
            ))
            .eval()
            .unwrap();
        assert!(reply.is_none());
        assert_eq!((got, text.as_bytes().as_ref()), (i64::from(status), body));
    }
}

#[test]
fn a_redirect_is_not_followed() {
    let elsewhere = json_server();
    let location = format!("{}/", elsewhere.endpoint());
    let redirecting = Server::start(move |_| {
        Reply::Send(format!("HTTP/1.1 307 Temporary Redirect\r\nlocation: {location}\r\ncontent-length: 0\r\n\r\n").into_bytes())
    });
    let lua = lua();
    let status: i64 = lua
        .load(format!(r#"local reply, status = aws.request_json(cfg("{}"), "dynamodb", "T", "{{}}") assert(reply == nil) return status"#, redirecting.endpoint()))
        .eval()
        .unwrap();
    assert_eq!(status, 307);
    assert!(elsewhere.requests().is_empty());
}

#[test]
fn a_reply_that_is_not_json_is_a_typed_error() {
    let lua = lua();
    for body in [
        &b""[..],
        b"not json",
        br#"{"a":1} trailing"#,
        b"[1,",
        b"\xff\xfe",
    ] {
        let server = Server::start(move |_| Reply::Send(response(200, "application/json", body)));
        let (kind, message) = raised(
            &lua,
            &format!(
                r#"return aws.request_json(cfg("{}"), "dynamodb", "T", "{{}}")"#,
                server.endpoint()
            ),
        );
        assert_eq!(kind, "invalid_response", "{body:?}");
        assert!(message.starts_with("the reply is not JSON: "), "{message}");
    }
    let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
    let server =
        Server::start(move |_| Reply::Send(response(200, "application/json", deep.as_bytes())));
    let (kind, _) = raised(
        &lua,
        &format!(
            r#"return aws.request_json(cfg("{}"), "dynamodb", "T", "{{}}")"#,
            server.endpoint()
        ),
    );
    assert_eq!(kind, "invalid_response");
}

#[test]
fn transport_failures_are_typed_errors() {
    let lua = lua();
    let (kind, _) = raised(
        &lua,
        &format!(
            r#"return aws.request_json(cfg("http://127.0.0.1:{}"), "dynamodb", "T", "{{}}")"#,
            closed_port()
        ),
    );
    assert_eq!(kind, "connect");

    // an https endpoint is signed and sent the same way: nothing listens here, so it fails to connect
    let (kind, _) = raised(
        &lua,
        &format!(
            r#"return aws.request_json(cfg("https://127.0.0.1:{}"), "dynamodb", "T", "{{}}")"#,
            closed_port()
        ),
    );
    assert_eq!(kind, "connect");

    let silent = Server::start(|_| Reply::Stall(Duration::from_secs(5)));
    let started = std::time::Instant::now();
    let (kind, message) = raised(
        &lua,
        &format!(
            r#"return aws.request_json(cfg("{}", {{ timeout = 0.3 }}), "dynamodb", "T", "{{}}")"#,
            silent.endpoint()
        ),
    );
    assert_eq!(kind, "timed_out");
    assert!(message.contains("timed out") || !message.is_empty());
    assert!(started.elapsed() < Duration::from_secs(4));
    let limit: String = lua
        .load(format!(
            r#"local ok, caught = pcall(aws.request_json, cfg("{}", {{ timeout = 0.3 }}), "dynamodb", "T", "{{}}") return aws.error_of(caught).limit"#,
            silent.endpoint()
        ))
        .eval()
        .unwrap();
    assert_eq!(limit, "timeout");

    let closing = Server::start(|_| Reply::Close);
    let (kind, _) = raised(
        &lua,
        &format!(
            r#"return aws.request_json(cfg("{}"), "dynamodb", "T", "{{}}")"#,
            closing.endpoint()
        ),
    );
    assert_eq!(kind, "connection_lost");

    let garbage = Server::start(|_| Reply::Send(b"this is not http\r\n\r\n".to_vec()));
    let (kind, _) = raised(
        &lua,
        &format!(
            r#"return aws.request_json(cfg("{}"), "dynamodb", "T", "{{}}")"#,
            garbage.endpoint()
        ),
    );
    assert_eq!(kind, "bad_response");
}

#[test]
fn a_request_that_cannot_be_signed_sends_nothing() {
    let server = json_server();
    let lua = lua();
    let (kind, _) = raised(
        &lua,
        &format!(
            r#"return aws.request_json(cfg("{}", {{ timeout = -1 }}), "dynamodb", "T", "{{}}")"#,
            server.endpoint()
        ),
    );
    assert_eq!(kind, "invalid_input");
    assert!(server.requests().is_empty());
}

#[test]
fn the_same_connection_serves_the_next_call() {
    let server = json_server();
    let lua = lua();
    lua.load(format!(
        r#"local c = cfg("{}") for _ = 1, 4 do assert(aws.dynamodb_get_item(c, '{BODY}')) end"#,
        server.endpoint()
    ))
    .exec()
    .unwrap();
    assert_eq!(server.requests().len(), 4);
    assert_eq!(server.connections.load(Ordering::SeqCst), 1);
}

#[test]
fn a_large_body_and_reply_go_through() {
    let big = "x".repeat(2 * 1024 * 1024);
    let reply = format!(r#"{{"blob":"{big}"}}"#);
    let server =
        Server::start(move |_| Reply::Send(response(200, "application/json", reply.as_bytes())));
    let lua = lua();
    let sent = format!(r#"{{"blob":"{big}"}}"#);
    lua.globals().set("sent", sent.clone()).unwrap();
    let length: usize = lua
        .load(format!(r#"local reply = assert(aws.request_json(cfg("{}"), "dynamodb", "T", sent)) return #reply.blob"#, server.endpoint()))
        .eval()
        .unwrap();
    assert_eq!(length, big.len());
    assert_eq!(server.requests()[0].body.len(), sent.len());
}

#[test]
fn error_of_reads_only_this_modules_errors() {
    let lua = lua();
    let (a, b, c): (bool, bool, bool) = lua
        .load(
            r#"local _, mine = pcall(aws.sign_json, cfg("ftp://x"), "d", "t", "{}", "20261204T010203Z")
            local _, plain = pcall(error, "plain")
            return aws.error_of(mine) ~= nil, aws.error_of(plain) == nil, aws.error_of(nil) == nil"#,
        )
        .eval()
        .unwrap();
    assert!(a && b && c);
}

#[test]
fn a_net_error_keeps_its_kind() {
    use neoc_net::TimeLimit as Net;
    let reason = || "why".to_owned();
    for (error, expected) in [
        (
            NetError::InvalidInput { reason: reason() },
            AwsError::InvalidInput { reason: reason() },
        ),
        (
            NetError::InvalidUrl { reason: reason() },
            AwsError::InvalidInput { reason: reason() },
        ),
        (
            NetError::Connect { reason: reason() },
            AwsError::Connect { reason: reason() },
        ),
        (
            NetError::Tls { reason: reason() },
            AwsError::Tls { reason: reason() },
        ),
        (
            NetError::TooLarge { max_body: 9 },
            AwsError::TooLarge { max_body: 9 },
        ),
        (
            NetError::ConnectionLost { reason: reason() },
            AwsError::ConnectionLost { reason: reason() },
        ),
        (
            NetError::BadResponse { reason: reason() },
            AwsError::BadResponse { reason: reason() },
        ),
        (
            NetError::Other { reason: reason() },
            AwsError::Other { reason: reason() },
        ),
    ] {
        assert_eq!(AwsError::from(error), expected);
    }
    for (net, ours) in [
        (Net::ConnectTimeout, TimeLimit::ConnectTimeout),
        (Net::IdleTimeout, TimeLimit::IdleTimeout),
        (Net::Timeout, TimeLimit::Timeout),
        (Net::System, TimeLimit::System),
    ] {
        assert_eq!(
            AwsError::from(NetError::TimedOut {
                limit: net,
                reason: reason()
            }),
            AwsError::TimedOut {
                limit: ours,
                reason: reason()
            }
        );
    }
    // redirects are never followed and the rest are a WebSocket's: none of them is a kind of this module
    for error in [
        NetError::TooManyRedirects { max_redirects: 3 },
        NetError::Status {
            code: 101,
            body: String::new(),
        },
        NetError::Protocol { reason: reason() },
    ] {
        let text = error.to_string();
        assert_eq!(AwsError::from(error), AwsError::Other { reason: text });
    }
}
