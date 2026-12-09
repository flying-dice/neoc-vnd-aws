//! `require("@aws")`: a SigV4 client for AWS JSON APIs as a native neoc module. It is the Luau client this repository
//! held before (`compat/aws.luau`, in git history from the commits that added it), ported to neoc's native ABI with
//! the same three functions, the same signing and the same status contract.
//!
//! | Function                                              | What it does                                              |
//! |-------------------------------------------------------|-----------------------------------------------------------|
//! | `sign_json(config, service, target, body, timestamp)` | the signed headers of a root-path JSON `POST`              |
//! | `request_json(config, service, target, body)`         | signs, sends and reads the reply                          |
//! | `dynamodb_get_item(config, body)`                     | `request_json` for DynamoDB's `GetItem`                   |
//! | `error_of(caught)`                                    | the typed error a call raised, from what `pcall` caught   |
//!
//! ```lua
//! local aws = require("@aws")
//! local reply, status, text = aws.dynamodb_get_item({
//!     endpoint = "http://localstack:4566",
//!     region = "us-east-1",
//!     access_key = "test",
//!     secret_key = "test",
//! }, '{"TableName":"bench","Key":{"id":{"S":"one"}}}')
//! if not reply then error(tostring(status) .. " " .. tostring(text)) end
//! print(reply.Item.id.S)
//! ```
//!
//! The contract of a call is the old client's:
//!
//! - A 2xx answer is `reply, status`: the JSON body as plain Luau values (objects are tables, arrays are sequences
//!   that stay arrays when written out again, `null` is `aws.null`).
//! - Any other status is `nil, status, text`: the status and the body as the server sent it. Redirects are not
//!   followed, so a 3xx is one of these.
//! - Anything else that fails is **raised** as a typed error whose `kind` says what: `invalid_input` (the config, the
//!   timestamp or the call's arguments), `connect`, `tls`, `timed_out`, `too_large`, `connection_lost`, `bad_response`,
//!   `invalid_response` (a 2xx body that is not JSON) or `other`. `aws.error_of(caught)` reads one back from what
//!   `pcall` returned.
//!
//! What differs from the Luau client:
//!
//! - A native module cannot yield, so a call **blocks the script until the response is complete or `timeout` passes**
//!   (5 s unless the config says otherwise; connecting is bounded by 10 s). Other coroutines of the same script do not
//!   run meanwhile.
//! - The reply is plain tables (`reply.Item.id.S`), not a `lib:json` handle (`reply:get("Item"):get("id"):get("S")`);
//!   the body is read whole, at most 64 MiB, and `null` is `aws.null` where the handle read it as `nil`.
//! - The config is checked: a misspelt or mistyped field, an empty or ill-formed region, service or key, a `timeout`
//!   that is not positive and a timestamp that is not `YYYYMMDDTHHMMSSZ` are `invalid_input`, where the Luau client
//!   signed whatever it was given.
//! - The `Host` the request is sent with is the one that was signed (the endpoint's host and port as written).
//!
//! A native module has the process's full power, so it is granted by its library name (`--allow aws`, or
//! `{ "allow": ["aws"] }` in `neoc.json`) and a script that holds the grant can reach any host the machine can: the
//! module has no host allow-list of its own. Give the credentials to the call by injection (an environment variable
//! the app reads, a secret store); the module reads none itself, and never logs or returns the `secret_key`.
//! `sign_json` intentionally returns the signed headers: its `authorization` carries the access key id and, when the
//! config has a `session_token`, `x-amz-security-token` carries that token, so treat the result as sensitive.

// What mlua-ir's macros imply for the module below: a script's value is read before the call, so a function takes it
// owned (`needless_pass_by_value`).
#![allow(clippy::needless_pass_by_value, clippy::module_inception)]

use neoc_module::{mlua, mlua_ir};

mod client;
mod sigv4;

/// Pushes the one JSON document `body` holds onto the Lua stack, or says why it is not one.
fn read(push: neoc_module::serde::Push, body: &[u8]) -> Result<(), String> {
    let mut reader = serde_json::Deserializer::from_slice(body);
    push.value(&mut reader)?;
    reader.end().map_err(|e| e.to_string())
}

/// A SigV4 client for AWS JSON APIs, for neoc.
#[mlua_ir::module("aws")]
mod api {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{client, mlua, mlua_ir, read, sigv4};
    use mlua::Lua;
    use mlua_ir::{Bytes, Caught, Live, LuaError, Raise, Raised, Shape};
    use neoc_module::serde::Options;
    use neoc_net::NetError;
    use serde::{Deserialize, Serialize};

    mlua_ir::unknown_reason!(
        /// Why a reply has no declared shape.
        Reply = "whatever JSON the service answered: its shape is the API's, not this module's"
    );

    /// The service to sign for and where to send it. Pass an explicit endpoint and region.
    #[derive(Debug, Clone, Deserialize, Shape)]
    #[serde(deny_unknown_fields)]
    pub struct Config {
        /// `http://host[:port]` or `https://host[:port]`, with no path (trailing slashes are ignored).
        pub endpoint: String,
        /// The signing region, such as `us-east-1`.
        pub region: String,
        /// The access key id.
        pub access_key: String,
        /// The secret access key.
        pub secret_key: String,
        /// The session token of temporary credentials: sent as `x-amz-security-token` and signed.
        pub session_token: Option<String>,
        /// Seconds the whole request may take, 5 when not given.
        pub timeout: Option<f64>,
        /// The `content-type` to sign and send, `application/x-amz-json-1.0` when not given: another AWS JSON API
        /// version (`application/x-amz-json-1.1`) names it here.
        pub content_type: Option<String>,
    }

    /// The headers a signed request carries, by their lower-case names.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Shape)]
    pub struct SignedHeaders {
        /// The signed `content-type`.
        #[serde(rename = "content-type")]
        pub content_type: String,
        /// The signing time, `YYYYMMDDTHHMMSSZ`.
        #[serde(rename = "x-amz-date")]
        pub x_amz_date: String,
        /// The session token, when the config has one.
        #[serde(
            rename = "x-amz-security-token",
            skip_serializing_if = "Option::is_none"
        )]
        pub x_amz_security_token: Option<String>,
        /// The operation, such as `DynamoDB_20120810.GetItem`.
        #[serde(rename = "x-amz-target")]
        pub x_amz_target: String,
        /// `AWS4-HMAC-SHA256 Credential=..., SignedHeaders=..., Signature=...`.
        pub authorization: String,
    }

    /// The time limit a `timed_out` request passed.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Shape)]
    #[serde(rename_all = "snake_case")]
    pub enum TimeLimit {
        /// Connecting (the name lookup, the TCP connect and the TLS handshake) took longer than 10 s.
        ConnectTimeout,
        /// No data moved in either direction for 60 s.
        IdleTimeout,
        /// The whole request took longer than `timeout`.
        Timeout,
        /// The operating system gave up on the connection by a limit of its own.
        System,
    }

    impl From<neoc_net::TimeLimit> for TimeLimit {
        fn from(limit: neoc_net::TimeLimit) -> Self {
            match limit {
                neoc_net::TimeLimit::ConnectTimeout => Self::ConnectTimeout,
                neoc_net::TimeLimit::IdleTimeout => Self::IdleTimeout,
                neoc_net::TimeLimit::Timeout => Self::Timeout,
                neoc_net::TimeLimit::System => Self::System,
            }
        }
    }

    /// Why a call failed. These are raised; `error_of` reads one back. A status other than 2xx is not one of them: it
    /// is `nil, status, text`.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, thiserror::Error, LuaError)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    pub enum AwsError {
        /// The config, the timestamp or an argument is refused before anything is signed or sent.
        #[error("{reason}")]
        InvalidInput {
            /// What was refused, and why.
            reason: String,
        },
        /// No connection could be made: the name did not resolve, or the host refused or could not be reached.
        #[error("{reason}")]
        Connect {
            /// What the transport said.
            reason: String,
        },
        /// The TLS handshake failed, usually over the certificate.
        #[error("{reason}")]
        Tls {
            /// What the handshake said.
            reason: String,
        },
        /// A time limit passed: connecting, no data arriving, or the whole request.
        #[error("{reason}")]
        TimedOut {
            /// Which limit.
            limit: TimeLimit,
            /// The limit and how long it was.
            reason: String,
        },
        /// The response body is longer than 64 MiB.
        #[error("the response body is longer than {max_body} bytes")]
        TooLarge {
            /// The limit that was passed, in bytes.
            max_body: u64,
        },
        /// The connection ended or failed after it was made, before the response was complete.
        #[error("{reason}")]
        ConnectionLost {
            /// What the transport said.
            reason: String,
        },
        /// The server answered with something that is not valid HTTP.
        #[error("{reason}")]
        BadResponse {
            /// What the parser said.
            reason: String,
        },
        /// A 2xx answer whose body is not JSON (or nests deeper than 127 levels).
        #[error("the reply is not JSON: {reason}")]
        InvalidResponse {
            /// What the parser said.
            reason: String,
        },
        /// Anything else, reported and never hidden.
        #[error("{reason}")]
        Other {
            /// What went wrong.
            reason: String,
        },
    }

    impl From<NetError> for AwsError {
        fn from(error: NetError) -> Self {
            match error {
                NetError::InvalidInput { reason } | NetError::InvalidUrl { reason } => {
                    Self::InvalidInput { reason }
                }
                NetError::Connect { reason } => Self::Connect { reason },
                NetError::Tls { reason } => Self::Tls { reason },
                NetError::TimedOut { limit, reason } => Self::TimedOut {
                    limit: limit.into(),
                    reason,
                },
                NetError::TooLarge { max_body } => Self::TooLarge { max_body },
                NetError::ConnectionLost { reason } => Self::ConnectionLost { reason },
                NetError::BadResponse { reason } => Self::BadResponse { reason },
                // redirects are never followed, and the rest are a WebSocket's kinds
                other @ (NetError::TooManyRedirects { .. }
                | NetError::Status { .. }
                | NetError::Protocol { .. }
                | NetError::Other { .. }) => Self::Other {
                    reason: other.to_string(),
                },
            }
        }
    }

    fn invalid(reason: impl Into<String>) -> AwsError {
        AwsError::InvalidInput {
            reason: reason.into(),
        }
    }

    /// JSON null, as a reply carries it.
    #[allow(non_upper_case_globals)]
    pub const null: mlua_ir::Null = mlua_ir::Null;

    /// What a signed request is, checked: the headers to send, the endpoint's host and whether it is `https`.
    struct Signed {
        headers: SignedHeaders,
        host: String,
        tls: bool,
        timeout: f64,
    }

    /// A region, service or access key goes into the credential scope: visible ASCII with no `/`.
    fn scope_part(name: &str, value: &str) -> Result<(), AwsError> {
        if value.is_empty() || !value.bytes().all(|b| b.is_ascii_graphic() && b != b'/') {
            return Err(invalid(format!(
                "{name} must be visible ASCII without `/`, and not empty"
            )));
        }
        Ok(())
    }

    /// A header value: no control characters.
    fn header_part(name: &str, value: &str) -> Result<(), AwsError> {
        if value.is_empty() || value.bytes().any(|b| b.is_ascii_control()) {
            return Err(invalid(format!(
                "{name} must not be empty or hold control characters"
            )));
        }
        Ok(())
    }

    fn sign(
        config: &Config,
        service: &str,
        target: &str,
        body: &[u8],
        timestamp: &str,
    ) -> Result<Signed, AwsError> {
        let (tls, host) = sigv4::endpoint(&config.endpoint).map_err(invalid)?;
        scope_part("region", &config.region)?;
        scope_part("access_key", &config.access_key)?;
        scope_part("service", service)?;
        header_part("target", target)?;
        let content_type = config
            .content_type
            .as_deref()
            .unwrap_or("application/x-amz-json-1.0");
        header_part("content_type", content_type)?;
        if let Some(token) = &config.session_token {
            header_part("session_token", token)?;
        }
        let timeout = config.timeout.unwrap_or(5.0);
        if !timeout.is_finite() || timeout <= 0.0 {
            return Err(invalid("timeout must be a positive number of seconds"));
        }
        if !sigv4::is_timestamp(timestamp) {
            return Err(invalid("timestamp must look like 20261204T010203Z"));
        }
        let authorization = sigv4::authorization(&sigv4::Request {
            access_key: &config.access_key,
            secret_key: &config.secret_key,
            session_token: config.session_token.as_deref(),
            region: &config.region,
            service,
            target,
            content_type,
            host,
            timestamp,
            body,
        });
        Ok(Signed {
            headers: SignedHeaders {
                content_type: content_type.to_owned(),
                x_amz_date: timestamp.to_owned(),
                x_amz_security_token: config.session_token.clone(),
                x_amz_target: target.to_owned(),
                authorization,
            },
            host: host.to_owned(),
            tls,
            timeout,
        })
    }

    /// Sign a root-path JSON `POST` of `body` to `service`'s `target` at `timestamp` (`YYYYMMDDTHHMMSSZ`), and return the
    /// headers to send (add `host`). Deterministic, and it sends nothing: it is what `request_json` signs with.
    ///
    /// ```luau
    /// local headers = aws.sign_json({
    ///     endpoint = "http://localstack:4566",
    ///     region = "us-east-1",
    ///     access_key = "test",
    ///     secret_key = "test",
    /// }, "dynamodb", "DynamoDB_20120810.GetItem", '{"TableName":"bench","Key":{"id":{"S":"one"}}}', "20261204T010203Z")
    /// assert(headers.authorization == "AWS4-HMAC-SHA256 Credential=test/20261204/us-east-1/dynamodb/aws4_request, SignedHeaders=content-type;host;x-amz-date;x-amz-target, Signature=953dfb215d9cebe12e3ac1813de2ed7e8a6eda4073abccd2dfa3dd6ce1d6765b")
    /// assert(headers["x-amz-target"] == "DynamoDB_20120810.GetItem")
    /// ```
    pub fn sign_json(
        config: Config,
        service: String,
        target: String,
        body: Bytes,
        timestamp: String,
    ) -> Result<SignedHeaders, Raise<AwsError>> {
        Ok(sign(&config, &service, &target, &body.0, &timestamp)?.headers)
    }

    /// The headers of a signed request as the client sends them, with the signed `host`.
    fn wire(signed: Signed) -> (Vec<(String, String)>, String, bool, f64) {
        let SignedHeaders {
            content_type,
            x_amz_date,
            x_amz_security_token,
            x_amz_target,
            authorization,
        } = signed.headers;
        let mut headers = vec![
            ("content-type".to_owned(), content_type),
            ("host".to_owned(), signed.host.clone()),
            ("x-amz-date".to_owned(), x_amz_date),
            ("x-amz-target".to_owned(), x_amz_target),
            ("authorization".to_owned(), authorization),
        ];
        if let Some(token) = x_amz_security_token {
            headers.push(("x-amz-security-token".to_owned(), token));
        }
        (headers, signed.host, signed.tls, signed.timeout)
    }

    /// The three results of a request: the reply and the status, or `nil`, the status and the text.
    type Answer = (Option<Live<Reply>>, Option<u16>, Option<Bytes>);

    /// Sign `body` at the current time, `POST` it to `config.endpoint`, and wait for the whole response. A 2xx answer is
    /// `reply, status`; any other status is `nil, status, text`; anything else that fails is raised (see `error_of`).
    ///
    /// ```luau
    /// local config = { endpoint = "http://127.0.0.1:1", region = "us-east-1", access_key = "test", secret_key = "test", timeout = 2 }
    /// local ok, caught = pcall(aws.request_json, config, "dynamodb", "DynamoDB_20120810.ListTables", "{}")
    /// local err = aws.error_of(caught)
    /// assert(not ok and err ~= nil and (err.kind == "connect" or err.kind == "timed_out"))
    /// ```
    pub fn request_json(
        lua: &Lua,
        config: Config,
        service: String,
        target: String,
        body: Bytes,
    ) -> mlua::Result<Result<Answer, Raise<AwsError>>> {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        exchange(
            lua,
            &config,
            &service,
            &target,
            body.0,
            &sigv4::timestamp(seconds),
        )
    }

    /// `request_json` at a given time.
    fn exchange(
        lua: &Lua,
        config: &Config,
        service: &str,
        target: &str,
        body: Vec<u8>,
        timestamp: &str,
    ) -> mlua::Result<Result<Answer, Raise<AwsError>>> {
        let signed = match sign(config, service, target, &body, timestamp) {
            Ok(signed) => signed,
            Err(error) => return Ok(Err(Raise(error))),
        };
        let (headers, host, tls, timeout) = wire(signed);
        let url = format!("{}://{host}/", if tls { "https" } else { "http" });
        let full = match client::post(lua, url, body, headers, timeout) {
            Ok(full) => full,
            Err(error) => return Ok(Err(Raise(error.into()))),
        };
        if !(200..300).contains(&full.status) {
            return Ok(Ok((None, Some(full.status), Some(Bytes(full.body)))));
        }
        let decoded =
            neoc_module::serde::decode(lua, &Options::JSON, |push| read(push, &full.body));
        let reply = decoded?;
        Ok(match reply {
            Ok(value) => Ok((Some(Live::new(value)), Some(full.status), None)),
            Err(reason) => Err(Raise(AwsError::InvalidResponse { reason })),
        })
    }

    /// `request_json` for DynamoDB's `GetItem`: the service `dynamodb`, the target `DynamoDB_20120810.GetItem` and
    /// the serialized request in `body`.
    ///
    /// ```luau
    /// local config = { endpoint = "http://127.0.0.1:1", region = "us-east-1", access_key = "test", secret_key = "test", timeout = 2 }
    /// local ok, caught = pcall(aws.dynamodb_get_item, config, '{"TableName":"bench","Key":{"id":{"S":"one"}}}')
    /// assert(not ok and aws.error_of(caught) ~= nil)
    /// ```
    pub fn dynamodb_get_item(
        lua: &Lua,
        config: Config,
        body: Bytes,
    ) -> mlua::Result<Result<Answer, Raise<AwsError>>> {
        request_json(
            lua,
            config,
            "dynamodb".to_owned(),
            "DynamoDB_20120810.GetItem".to_owned(),
            body,
        )
    }

    /// The `AwsError` a call of this module raised, read back from what `pcall` caught; `nil` for anything else.
    ///
    /// ```luau
    /// local ok, caught = pcall(aws.sign_json, { endpoint = "ftp://x", region = "r", access_key = "a", secret_key = "s" }, "dynamodb", "T", "{}", "20261204T010203Z")
    /// local err = aws.error_of(caught)
    /// assert(not ok and err ~= nil and err.kind == "invalid_input")
    /// assert(aws.error_of("not an error") == nil)
    /// ```
    pub fn error_of(caught: Caught) -> Option<Raised<AwsError>> {
        caught.of()
    }
}

neoc_module::module!(aws, api);

#[cfg(all(test, not(feature = "module")))]
#[path = "lib_tests.rs"]
mod tests;

#[cfg(all(test, not(feature = "module")))]
mod server_tests;
