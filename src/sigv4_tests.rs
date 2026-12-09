//! Unit tests of the signing in sigv4.rs, kept out of it so that coverage measures the module, not its tests. The
//! signatures are Botocore's (tests/fixtures/botocore-sigv4.json), made independently of this code.

use super::*;

fn fixtures() -> Vec<serde_json::Value> {
    let file: serde_json::Value =
        serde_json::from_str(include_str!("../tests/fixtures/botocore-sigv4.json")).unwrap();
    file["cases"].as_array().unwrap().clone()
}

fn text<'a>(case: &'a serde_json::Value, key: &str) -> &'a str {
    case[key].as_str().unwrap()
}

#[test]
fn matches_botocore_for_every_fixture() {
    let cases = fixtures();
    assert!(cases.len() >= 5);
    for case in &cases {
        let (_, host) = endpoint(text(case, "endpoint")).unwrap();
        let request = Request {
            access_key: text(case, "access_key"),
            secret_key: text(case, "secret_key"),
            session_token: case["session_token"].as_str(),
            region: text(case, "region"),
            service: text(case, "service"),
            target: text(case, "target"),
            content_type: text(case, "content_type"),
            host,
            timestamp: text(case, "timestamp"),
            body: text(case, "body").as_bytes(),
        };
        assert_eq!(
            authorization(&request),
            text(case, "authorization"),
            "{}",
            text(case, "name")
        );
    }
}

#[test]
fn the_body_the_host_and_the_secret_each_change_the_signature() {
    let case = &fixtures()[0];
    let request = |body: &'static [u8], host: &'static str, secret: &'static str| Request {
        access_key: "test",
        secret_key: secret,
        session_token: None,
        region: "us-east-1",
        service: "dynamodb",
        target: "DynamoDB_20120810.GetItem",
        content_type: "application/x-amz-json-1.0",
        host,
        timestamp: text(case, "timestamp"),
        body,
    };
    let base = authorization(&request(b"{}", "localstack:4566", "test"));
    assert_ne!(
        base,
        authorization(&request(b"{ }", "localstack:4566", "test"))
    );
    assert_ne!(
        base,
        authorization(&request(b"{}", "localstack:4567", "test"))
    );
    assert_ne!(
        base,
        authorization(&request(b"{}", "localstack:4566", "other"))
    );
    assert_eq!(
        base,
        authorization(&request(b"{}", "localstack:4566", "test"))
    );
}

#[test]
fn sha256_of_known_text() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn endpoints() {
    assert_eq!(
        endpoint("http://localstack:4566"),
        Ok((false, "localstack:4566"))
    );
    assert_eq!(
        endpoint("https://dynamodb.eu-west-2.amazonaws.com/"),
        Ok((true, "dynamodb.eu-west-2.amazonaws.com"))
    );
    assert_eq!(
        endpoint("http://127.0.0.1:8000///"),
        Ok((false, "127.0.0.1:8000"))
    );
    for bad in [
        "",
        "localstack:4566",
        "ftp://localstack",
        "HTTP://localstack",
        "http://",
        "https:///",
        "http://host/path",
        "http://user@host",
        "http://host?x=1",
        "http://[::1]:80",
        "http://host name",
        "http://h\u{f6}st",
    ] {
        assert!(endpoint(bad).is_err(), "{bad}");
    }
}

#[test]
fn timestamps_are_checked() {
    assert!(is_timestamp("20261204T010203Z"));
    for bad in [
        "",
        "20261204",
        "2026-12-04T01:02:03Z",
        "20261204T010203",
        "20261204t010203Z",
        "2026120aT010203Z",
        "20261204T01020\u{e9}Z",
    ] {
        assert!(!is_timestamp(bad), "{bad}");
    }
}

#[test]
fn formats_unix_seconds_as_a_timestamp() {
    for (seconds, expected) in [
        (0, "19700101T000000Z"),
        (946_684_799, "19991231T235959Z"),
        (951_868_800, "20000301T000000Z"),
        (1_709_208_000, "20240229T120000Z"),
        (1_796_346_123, "20261204T010203Z"),
        (2_147_483_648, "20380119T031408Z"),
        (4_107_628_799, "21000301T235959Z"),
        (13_574_563_201, "24000229T000001Z"),
    ] {
        assert_eq!(timestamp(seconds), expected, "{seconds}");
        assert!(is_timestamp(&timestamp(seconds)));
    }
    // the largest time is still some timestamp, never a panic
    assert!(timestamp(u64::MAX).ends_with('Z'));
}
