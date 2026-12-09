//! The executable spec: the Gherkin features in `features/`, plus the standard ones neoc-module-spec ships (require,
//! types, performance), run against the built module as a black box by the neoc module kit (`neoc-kit spec`).
//!
//! Signatures are checked two ways that do not share code with the module: against the ones Botocore made
//! (tests/fixtures/botocore-sigv4.json), and, for a request that really went over the loopback, by re-deriving the
//! SigV4 signature here, step by step from AWS's published algorithm, from what the server received. Every service in
//! these scenarios is a thread of this process listening on 127.0.0.1: nothing leaves the machine.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use cucumber::{given, then, when};
use hmac::{Hmac, Mac};
use neoc_module_spec::{Spec, luau_text};
use sha2::{Digest, Sha256};

/// A public example secret (the AWS documentation's); never a real credential.
const SECRET: &str = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY";
const ACCESS: &str = "AKIDEXAMPLE";

/// The Botocore fixtures: signatures made by Botocore, with the inputs that made them.
fn botocore() -> Vec<serde_json::Value> {
    let file: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/botocore-sigv4.json"))
            .expect("the fixtures are JSON");
    file["cases"].as_array().expect("cases").clone()
}

fn fixture_named(name: &str) -> serde_json::Value {
    botocore()
        .into_iter()
        .find(|case| case["name"] == name)
        .unwrap_or_else(|| panic!("no Botocore fixture named {name}"))
}

// ---------------------------------------------------------------- a loopback service

/// A request the service received.
#[derive(Clone, Debug)]
struct Seen {
    request_line: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// What the service does with a request.
#[derive(Clone)]
enum Answer {
    Status(u16, Vec<u8>),
    Close,
    Stall,
    NotHttp,
}

struct Service {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
}

/// The scenario's service and the config its calls use.
#[derive(Default)]
struct Scenario {
    service: Option<Service>,
    /// `key = value` fields added to (or replacing) the config.
    config: Vec<(String, String)>,
    /// The secret the config signs with.
    secret: Option<String>,
    /// The size of the reply blob the service was told to send, for the size scenarios.
    blob: usize,
    /// Whether the scenario's call has been made: a Then step that reads the outcome makes it, and a step about what
    /// the service received makes it first when nothing has.
    ran: bool,
}

fn start(answer: Answer) -> Service {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let port = listener.local_addr().expect("address").port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (log, answer) = (log.clone(), answer.clone());
            thread::spawn(move || serve(stream, &log, &answer));
        }
    });
    Service { port, seen }
}

fn serve(mut stream: TcpStream, log: &Mutex<Vec<Seen>>, answer: &Answer) {
    let mut buffer = Vec::new();
    loop {
        let end = loop {
            if let Some(at) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                break at;
            }
            let mut chunk = [0u8; 65536];
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => buffer.extend_from_slice(&chunk[..n]),
            }
        };
        let head = String::from_utf8_lossy(&buffer[..end]).into_owned();
        let mut lines = head.split("\r\n");
        let request_line = lines.next().unwrap_or_default().to_owned();
        let headers: Vec<(String, String)> = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
            .collect();
        let length = headers
            .iter()
            .find(|(name, _)| name == "content-length")
            .and_then(|(_, value)| value.parse::<usize>().ok())
            .unwrap_or(0);
        while buffer.len() < end + 4 + length {
            let mut chunk = [0u8; 65536];
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => buffer.extend_from_slice(&chunk[..n]),
            }
        }
        let body = buffer[end + 4..end + 4 + length].to_vec();
        buffer.drain(..end + 4 + length);
        log.lock().expect("log").push(Seen {
            request_line,
            headers,
            body,
        });
        match answer {
            Answer::Status(status, body) => {
                let mut out = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/x-amz-json-1.0\r\ncontent-length: {}\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                out.extend_from_slice(body);
                if stream.write_all(&out).is_err() {
                    return;
                }
            }
            Answer::Close => return,
            Answer::Stall => {
                thread::sleep(Duration::from_secs(10));
                return;
            }
            Answer::NotHttp => {
                let _ = stream.write_all(b"this is not http\r\n\r\n");
                return;
            }
        }
    }
}

#[given(regex = r"^a loopback service answering (\d+) with (.+)$")]
fn answering(world: &mut Spec, status: u16, body: String) {
    world.state::<Scenario>().service = Some(start(Answer::Status(status, body.into_bytes())));
}

#[given(regex = r"^a loopback service whose (\d+) answer is text that is not UTF-8$")]
fn answering_binary(world: &mut Spec, status: u16) {
    world.state::<Scenario>().service = Some(start(Answer::Status(
        status,
        b"bad \xff\xfe bytes".to_vec(),
    )));
}

#[given(
    regex = r"^a loopback service whose 200 answer is a JSON document nested (\d+) levels deep$"
)]
fn answering_deep(world: &mut Spec, levels: usize) {
    let body = format!("{}{}", "[".repeat(levels), "]".repeat(levels));
    world.state::<Scenario>().service = Some(start(Answer::Status(200, body.into_bytes())));
}

#[given(
    regex = r"^a loopback service whose 200 answer is a JSON document holding a string of (\d+) MB$"
)]
fn answering_large(world: &mut Spec, megabytes: usize) {
    let blob = megabytes << 20;
    let body = format!(r#"{{"blob":"{}"}}"#, "x".repeat(blob));
    let scenario = world.state::<Scenario>();
    scenario.blob = blob;
    scenario.service = Some(start(Answer::Status(200, body.into_bytes())));
}

#[given(regex = r"^a loopback service that closes the connection without answering$")]
fn closing(world: &mut Spec) {
    world.state::<Scenario>().service = Some(start(Answer::Close));
}

#[given(regex = r"^a loopback service that does not answer$")]
fn stalling(world: &mut Spec) {
    world.state::<Scenario>().service = Some(start(Answer::Stall));
}

#[given(regex = r"^a loopback service that answers with something that is not HTTP$")]
fn not_http(world: &mut Spec) {
    world.state::<Scenario>().service = Some(start(Answer::NotHttp));
}

#[given(regex = r"^nothing is listening on the loopback port$")]
fn nothing_listening(world: &mut Spec) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let port = listener.local_addr().expect("address").port();
    drop(listener);
    world.state::<Scenario>().service = Some(Service {
        port,
        seen: Arc::default(),
    });
}

#[given(regex = r"^the config has (\w+) = (.+)$")]
fn config_has(world: &mut Spec, key: String, value: String) {
    world.state::<Scenario>().config.push((key, value));
}

#[given(regex = r"^the config signs with the secret (\S+)$")]
fn config_secret(world: &mut Spec, secret: String) {
    world.state::<Scenario>().secret = Some(secret);
}

/// The config table the scenario's calls pass, as Luau.
fn config(world: &mut Spec) -> String {
    let scenario = world.state::<Scenario>();
    let port = scenario
        .service
        .as_ref()
        .expect("a Given step starts the service")
        .port;
    let secret = scenario.secret.clone().unwrap_or_else(|| SECRET.to_owned());
    let mut fields = vec![
        (
            "endpoint".to_owned(),
            format!("\"http://127.0.0.1:{port}\""),
        ),
        ("region".to_owned(), "\"us-east-1\"".to_owned()),
        ("access_key".to_owned(), format!("\"{ACCESS}\"")),
        ("secret_key".to_owned(), format!("\"{secret}\"")),
        ("timeout".to_owned(), "5".to_owned()),
    ];
    for (key, value) in scenario.config.clone() {
        fields.retain(|(name, _)| *name != key);
        fields.push((key, value));
    }
    let fields: Vec<String> = fields
        .into_iter()
        .map(|(key, value)| format!("{key} = {value}"))
        .collect();
    format!("{{ {} }}", fields.join(", "))
}

/// The scenario's call, run in neoc: what a Then step that reads the outcome does.
fn run(world: &mut Spec, expect: &str) -> neoc_module_spec::Outcome {
    world.state::<Scenario>().ran = true;
    world.outcome(expect)
}

/// A call wrapped so that its three results are one table: `{ reply, status, text }`.
fn wrapped(call: &str) -> String {
    format!(
        "(function() local reply, status, text = {call} return {{ reply = reply, status = status, text = text }} end)()"
    )
}

// ---------------------------------------------------------------- sign_json

/// What the last Botocore step signed, and the signature Botocore made.
#[derive(Default)]
struct Botocore(String);

#[when(regex = r"^I sign the Botocore fixture (\S+)$")]
fn sign_fixture(world: &mut Spec, name: String) {
    let case = fixture_named(&name);
    let text = |key: &str| luau_text(case[key].as_str().expect(key));
    let token = case["session_token"]
        .as_str()
        .map_or(String::new(), |token| {
            format!(", session_token = {}", luau_text(token))
        });
    world.call = Some(format!(
        "aws.sign_json({{ endpoint = {}, region = {}, access_key = {}, secret_key = {}, content_type = {}{token} }}, {}, {}, {}, {})",
        text("endpoint"),
        text("region"),
        text("access_key"),
        text("secret_key"),
        text("content_type"),
        text("service"),
        text("target"),
        text("body"),
        text("timestamp"),
    ));
    world.state::<Botocore>().0 = case["authorization"]
        .as_str()
        .expect("authorization")
        .to_owned();
}

#[then(regex = r"^I get the signature Botocore made$")]
fn botocore_signature(world: &mut Spec) {
    let expected = world.state::<Botocore>().0.clone();
    let outcome = run(world, r#"print("value\t" .. value.authorization)"#);
    assert_eq!(
        outcome.kind, "value",
        "{}: {}",
        outcome.kind, outcome.detail
    );
    assert_eq!(outcome.detail, expected);
}

#[then(regex = r"^the signed headers are (.+)$")]
fn signed_headers(world: &mut Spec, names: String) {
    let outcome = run(
        world,
        r#"local names = {} for name in pairs(value) do names[#names + 1] = name end table.sort(names)
        print("value\t" .. table.concat(names, ","))"#,
    );
    assert_eq!(
        outcome.kind, "value",
        "{}: {}",
        outcome.kind, outcome.detail
    );
    let mut expected: Vec<&str> = names.split(',').map(str::trim).collect();
    expected.sort_unstable();
    assert_eq!(outcome.detail, expected.join(","));
}

// ---------------------------------------------------------------- request_json and dynamodb_get_item

#[when(regex = r"^I get a DynamoDB item with the body (.+)$")]
fn get_item(world: &mut Spec, body: String) {
    let config = config(world);
    world.call = Some(wrapped(&format!(
        "aws.dynamodb_get_item({config}, {})",
        luau_text(&body)
    )));
}

#[when(regex = r"^I request (\S+) of the service (\S+) with the body (.+)$")]
fn request(world: &mut Spec, target: String, service: String, body: String) {
    let config = config(world);
    world.call = Some(wrapped(&format!(
        "aws.request_json({config}, {}, {}, {})",
        luau_text(&service),
        luau_text(&target),
        luau_text(&body)
    )));
}

#[when(regex = r"^I request a target with a line break in it$")]
fn request_injection(world: &mut Spec) {
    let config = config(world);
    world.call = Some(wrapped(&format!(
        "aws.request_json({config}, \"dynamodb\", \"T\\r\\nx-injected: yes\", \"{{}}\")"
    )));
}

#[when(regex = r"^I request (\S+) of the service (\S+) with a body of (\d+) MB$")]
fn request_large(world: &mut Spec, target: String, service: String, megabytes: usize) {
    let config = config(world);
    world.call = Some(wrapped(&format!(
        "aws.request_json({config}, {}, {}, '{{\"blob\":\"' .. string.rep(\"y\", {}) .. '\"}}')",
        luau_text(&service),
        luau_text(&target),
        megabytes << 20
    )));
}

#[then(regex = r"^I get the reply (.+) and the status (\d+)$")]
fn reply(world: &mut Spec, expected: String, status: u16) {
    let expect = format!(
        "local expected = ({expected})\n\
         if equal(value.reply, expected) and value.status == {status} and value.text == nil then print(\"equal\") \
         else print(\"differs\\t\" .. show(value)) end"
    );
    let outcome = run(world, &expect);
    assert_eq!(
        outcome.kind, "equal",
        "got {}: {}",
        outcome.kind, outcome.detail
    );
}

#[then(regex = r"^I get no reply, the status (\d+) and the text (.+)$")]
fn status_and_text(world: &mut Spec, status: u16, text: String) {
    let expect = format!(
        "if value.reply == nil and value.status == {status} and value.text == {} then print(\"equal\") \
         else print(\"differs\\t\" .. show(value)) end",
        luau_text(&text)
    );
    let outcome = run(world, &expect);
    assert_eq!(
        outcome.kind, "equal",
        "got {}: {}",
        outcome.kind, outcome.detail
    );
}

#[then(regex = r"^I get no reply, the status (\d+) and the bytes that were sent$")]
fn status_and_binary_text(world: &mut Spec, status: u16) {
    let expect = format!(
        "if value.reply == nil and value.status == {status} and value.text == \"bad \\255\\254 bytes\" then print(\"equal\") \
         else print(\"differs\\t\" .. show(value)) end"
    );
    let outcome = run(world, &expect);
    assert_eq!(
        outcome.kind, "equal",
        "got {}: {}",
        outcome.kind, outcome.detail
    );
}

#[then(regex = r"^I get a reply with a string of (\d+) MB$")]
fn reply_blob(world: &mut Spec, megabytes: usize) {
    let outcome = run(
        world,
        r#"print("value\t" .. #value.reply.blob .. "\t" .. tostring(value.status))"#,
    );
    assert_eq!(
        outcome.kind, "value",
        "{}: {}",
        outcome.kind, outcome.detail
    );
    assert_eq!(outcome.detail, format!("{}\t200", megabytes << 20));
}

#[then(regex = r"^the call raises the typed error (\w+)$")]
fn raises_kind(world: &mut Spec, kind: String) {
    let outcome = run(world, r#"print("value\t" .. show(value))"#);
    assert_eq!(
        outcome.kind, "raised",
        "expected an error, got {}: {}",
        outcome.kind, outcome.detail
    );
    // a raised error reads `<op>: <kind>: <message>`
    assert!(
        outcome.detail.contains(&format!(": {kind}: ")),
        "{:?} is not a {kind} error",
        outcome.detail
    );
}

#[then(regex = r"^no error or result mentions the secret (\S+)$")]
fn no_secret(world: &mut Spec, secret: String) {
    let outcome = run(world, r#"print("value\t" .. show(value))"#);
    assert!(
        !outcome.detail.contains(&secret),
        "the secret is in: {}",
        outcome.detail
    );
}

// ---------------------------------------------------------------- what the service received

fn seen(world: &mut Spec) -> Vec<Seen> {
    if !world.state::<Scenario>().ran {
        run(world, r#"print("value\t" .. show(value))"#);
    }
    let service = world
        .state::<Scenario>()
        .service
        .as_ref()
        .expect("a service");
    service.seen.lock().expect("log").clone()
}

#[then(regex = r"^the service received (\d+) requests?$")]
fn received(world: &mut Spec, count: usize) {
    assert_eq!(seen(world).len(), count);
}

#[then(regex = r#"^the request had the header (\S+) "(.+)"$"#)]
fn had_header(world: &mut Spec, name: String, value: String) {
    let requests = seen(world);
    assert_eq!(
        requests.last().expect("a request").header(&name),
        Some(value.as_str()),
        "{name}"
    );
}

#[then(regex = r"^the request had no header (\S+)$")]
fn had_no_header(world: &mut Spec, name: String) {
    let requests = seen(world);
    assert_eq!(
        requests.last().expect("a request").header(&name),
        None,
        "{name}"
    );
}

#[then(regex = r"^the request was a POST to / with the body (.+)$")]
fn was_post(world: &mut Spec, body: String) {
    let requests = seen(world);
    let request = requests.last().expect("a request");
    assert_eq!(request.request_line, "POST / HTTP/1.1");
    assert_eq!(String::from_utf8_lossy(&request.body), body);
}

#[then(regex = r"^the request had a body of at least (\d+) MB, correctly signed$")]
fn large_body_signed(world: &mut Spec, megabytes: usize) {
    let requests = seen(world);
    let request = requests.last().expect("a request");
    assert!(
        request.body.len() >= megabytes << 20,
        "the body is {} bytes",
        request.body.len()
    );
    verify(world, request);
}

#[then(regex = r"^the request was signed correctly for the secret in the config$")]
fn signed_correctly(world: &mut Spec) {
    let requests = seen(world);
    verify(world, requests.last().expect("a request"));
}

/// Re-derives the request's SigV4 signature from what arrived, from AWS's published algorithm, and compares.
fn verify(world: &mut Spec, request: &Seen) {
    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }
    fn mac(key: &[u8], data: &[u8]) -> Vec<u8> {
        let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("any key length");
        mac.update(data);
        mac.finalize().into_bytes().to_vec()
    }
    let secret = world
        .state::<Scenario>()
        .secret
        .clone()
        .unwrap_or_else(|| SECRET.to_owned());
    let authorization = request
        .header("authorization")
        .expect("an authorization header");
    let rest = authorization
        .strip_prefix("AWS4-HMAC-SHA256 Credential=")
        .expect("the algorithm");
    let (credential, rest) = rest.split_once(", SignedHeaders=").expect("signed headers");
    let (signed, signature) = rest.split_once(", Signature=").expect("a signature");
    let scope: Vec<&str> = credential.split('/').collect();
    assert_eq!(scope[0], ACCESS);
    let (date, region, service, terminator) = (scope[1], scope[2], scope[3], scope[4]);
    assert_eq!(terminator, "aws4_request");
    let stamp = request.header("x-amz-date").expect("x-amz-date");
    assert!(stamp.starts_with(date) && stamp.len() == 16, "{stamp}");
    // every header the request says it signed, as `name:value`, in the order it lists them
    let canonical_headers: String = signed
        .split(';')
        .map(|name| {
            format!(
                "{name}:{}\n",
                request
                    .header(name)
                    .unwrap_or_else(|| panic!("signed header {name} was not sent"))
            )
        })
        .collect();
    let canonical = format!(
        "POST\n/\n\n{canonical_headers}\n{signed}\n{}",
        hex(&Sha256::digest(&request.body))
    );
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{stamp}\n{date}/{region}/{service}/aws4_request\n{}",
        hex(&Sha256::digest(canonical.as_bytes()))
    );
    let mut key = mac(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    for part in [region, service, "aws4_request"] {
        key = mac(&key, part.as_bytes());
    }
    assert_eq!(
        hex(&mac(&key, to_sign.as_bytes())),
        signature,
        "the signature does not verify"
    );
    let port = world
        .state::<Scenario>()
        .service
        .as_ref()
        .expect("a service")
        .port;
    assert_eq!(
        request.header("host"),
        Some(format!("127.0.0.1:{port}").as_str())
    );
    assert!(
        signed.split(';').any(|name| name == "host"),
        "the host is signed"
    );
}

fn main() {
    neoc_module_spec::run(env!("CARGO_MANIFEST_DIR"));
}
