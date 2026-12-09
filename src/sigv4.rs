//! AWS Signature Version 4 for a root-path JSON POST: the signing the previous Luau client (`compat/aws.luau`) did, step
//! for step. No Lua here, so it is tested on its own against signatures Botocore made.
//!
//! The request signed is `POST /` with no query string, and exactly these headers, in this order (a header the call has
//! no value for is left out): `content-type`, `host`, `x-amz-date`, `x-amz-security-token`, `x-amz-target`.

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

/// What one request is signed over.
pub(crate) struct Request<'a> {
    pub access_key: &'a str,
    pub secret_key: &'a str,
    pub session_token: Option<&'a str>,
    pub region: &'a str,
    pub service: &'a str,
    pub target: &'a str,
    pub content_type: &'a str,
    /// The `Host` the request is sent with, as written in the endpoint (a port is part of it).
    pub host: &'a str,
    /// `YYYYMMDDTHHMMSSZ`.
    pub timestamp: &'a str,
    pub body: &'a [u8],
}

/// SHA-256 as lower-case hexadecimal.
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    // HMAC takes a key of any length, so this never fails.
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts a key of any length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

/// The `authorization` header value, and the signed-header list it names.
pub(crate) fn authorization(request: &Request) -> String {
    let date = &request.timestamp[..8];
    let scope = format!("{date}/{}/{}/aws4_request", request.region, request.service);
    let mut canonical_headers = format!(
        "content-type:{}\nhost:{}\nx-amz-date:{}",
        request.content_type, request.host, request.timestamp
    );
    let mut signed_headers = String::from("content-type;host;x-amz-date");
    if let Some(token) = request.session_token {
        canonical_headers.push_str("\nx-amz-security-token:");
        canonical_headers.push_str(token);
        signed_headers.push_str(";x-amz-security-token");
    }
    canonical_headers.push_str("\nx-amz-target:");
    canonical_headers.push_str(request.target);
    canonical_headers.push('\n');
    signed_headers.push_str(";x-amz-target");

    let canonical = format!(
        "POST\n/\n\n{canonical_headers}\n{signed_headers}\n{}",
        sha256_hex(request.body)
    );
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{}\n{scope}\n{}",
        request.timestamp,
        sha256_hex(canonical.as_bytes())
    );
    let key = hmac_sha256(
        format!("AWS4{}", request.secret_key).as_bytes(),
        date.as_bytes(),
    );
    let key = hmac_sha256(&key, request.region.as_bytes());
    let key = hmac_sha256(&key, request.service.as_bytes());
    let key = hmac_sha256(&key, b"aws4_request");
    format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={}",
        request.access_key,
        hex(&hmac_sha256(&key, to_sign.as_bytes()))
    )
}

/// The `host` of an endpoint, and whether it is `https`: `http://` or `https://`, a host of letters, digits, `.`, `-` and
/// `:` (so a port), and no path (trailing slashes are ignored). The previous client's rule.
pub(crate) fn endpoint(endpoint: &str) -> Result<(bool, &str), String> {
    let (tls, rest) = if let Some(rest) = endpoint.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = endpoint.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err("expected an HTTP(S) endpoint without a path".into());
    };
    let host = rest.trim_end_matches('/');
    let valid = !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'));
    if valid {
        Ok((tls, host))
    } else {
        Err("expected an HTTP(S) endpoint without a path".into())
    }
}

/// Whether `timestamp` is `YYYYMMDDTHHMMSSZ`, the form SigV4 dates a request in.
pub(crate) fn is_timestamp(timestamp: &str) -> bool {
    let bytes = timestamp.as_bytes();
    bytes.len() == 16
        && bytes[8] == b'T'
        && bytes[15] == b'Z'
        && bytes[..8]
            .iter()
            .chain(&bytes[9..15])
            .all(u8::is_ascii_digit)
}

/// `YYYYMMDDTHHMMSSZ` for a time given as seconds since the Unix epoch (UTC, as `chrono.utc_now():format` gave).
pub(crate) fn timestamp(unix_seconds: u64) -> String {
    let days = unix_seconds / 86_400;
    let rest = unix_seconds % 86_400;
    // days since 1970-01-01 to a civil date (Howard Hinnant's algorithm)
    let z = i64::try_from(days).unwrap_or(i64::MAX / 2) + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

#[cfg(all(test, not(feature = "module")))]
#[path = "sigv4_tests.rs"]
mod tests;
