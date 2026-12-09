# neoc-vnd-aws

[![Live CI status](https://github.com/flying-dice/neoc-vnd-aws/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/flying-dice/neoc-vnd-aws/actions/workflows/ci.yml)

<a href="https://github.com/flying-dice/neoc-vnd-aws/actions/workflows/ci.yml">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/flying-dice/neoc-vnd-aws/metrics/dashboard.dark.svg">
    <img alt="Module health dashboard (published from the metrics branch)" src="https://raw.githubusercontent.com/flying-dice/neoc-vnd-aws/metrics/dashboard.light.svg" width="420">
  </picture>
</a>

The CI badge above is live. This repository serves the dashboard from its dedicated `metrics` branch, rendered by the
pinned NeoC metrics reporter from the actual hosted CI snapshots. Automatic publication in every CI run awaits NeoC
PR #127, so the image is the latest published snapshot; this README carries no measured numbers of its own. Feature
coverage, unit coverage and performance are measured by CI (`kit spec`, `kit coverage-units`, the bench against the reference in
[`bench/kit.toml`](bench/kit.toml)); read them from the CI run.

`aws` signs root-path JSON `POST`s with AWS Signature Version 4 and sends them with NeoC's HTTP client. It is a native
[NeoC](https://github.com/flying-dice/neoc) module (the Cargo package `neoc-aws`, version 0.2.0): a shared library,
`neoc-aws.so` (`.dylib` on macOS), that `neoc` loads with `require("@aws")` and grants by its library name (`--allow aws`,
or `{ "allow": ["aws"] }` in `neoc.json`). It talks to DynamoDB, SQS, KMS and the other AWS services that use the JSON
protocol with `POST /` and an `X-Amz-Target` header, and to LocalStack and other emulators of them.

```luau
local aws = require("@aws")
local reply, status, text = aws.dynamodb_get_item({
    endpoint = "http://localstack:4566",
    region = "us-east-1",
    access_key = "test",
    secret_key = "test",
}, '{"TableName":"bench","Key":{"id":{"S":"one"}}}')
if not reply then
    error(tostring(status) .. " " .. tostring(text))
end
print(reply.Item.id.S)
```

## Get the library

**No native release exists yet.** The package version, 0.2.0, is the next one and is not tagged or published, so there are
no native release assets until the `v0.2.0` tag exists ([Releasing](#releasing-and-the-older-releases)). Once it does,
each release has one archive per machine, with a `.sha256` next to it. Download it once per machine, into a `native/`
folder in your project:

| machine | `t` | `e` |
|---|---|---|
| Linux x86-64 | `x86_64-unknown-linux-gnu` | `so` |
| Linux arm64 | `aarch64-unknown-linux-gnu` | `so` |
| macOS arm64 | `aarch64-apple-darwin` | `dylib` |
| macOS x86-64 | `x86_64-apple-darwin` | `dylib` |

```sh
v=0.2.0 t=x86_64-unknown-linux-gnu e=so   # your machine's row
a=neoc-aws-$v-$t.tar.gz
u=https://github.com/flying-dice/neoc-vnd-aws/releases/download/v$v
curl -fsSLO "$u/$a" && curl -fsSLO "$u/$a.sha256" && shasum -a 256 -c "$a.sha256" &&
  mkdir -p native && tar xzf "$a" -C native "neoc-aws.$e" "types/aws.d.luau" &&
  mv "native/neoc-aws.$e" "native/aws.$e" && rm "$a" "$a.sha256"
```

Nothing is unpacked unless both downloads succeed and `shasum` prints `OK`. Alias the library in your project's
`.luaurc` (`{ "aliases": { "aws": "./native/aws" } }`), require it as `require("@aws")`, and grant it by its library name,
in the project's `neoc.json` (`{ "allow": ["aws"] }`) or on the command line: `neoc run --allow aws main.luau`. The older
bare-name lookup (`require("aws")` with `LUA_CPATH`) still works in v0.3.0 but is deprecated and retired after it. Don't
commit `native/`. Native modules aren't supported on Windows. [NeoC's native-modules guide for
v0.3.0](https://github.com/flying-dice/neoc/blob/v0.3.0/_docs/native-modules/neoc.md) has the rest.

**What the grant means.** A native library has the process's full power: a script that holds `aws` can do anything the
process can, and reach any host the machine can (the module has no host allow-list of its own). Give the grant only to
the apps that need it, and trust where the file came from (the `.sha256` checks the archive against its download, not its
publisher).

The archive's declarations, now at `native/types/aws.d.luau`, declare `require("aws")` only, so luau-lsp rejects
`require("@aws")` with them as they are. Leave that file as it is and give luau-lsp a copy that also accepts the alias,
in place of it:

```sh
awk '{ print } $0 == "declare require: ((path: \"aws\") -> aws)" { printf "\t& ((path: \"@aws\") -> aws)\n" }' \
  native/types/aws.d.luau > aws.alias.d.luau
```

## API

| function | what it does |
|---|---|
| `sign_json(config, service, target, body, timestamp)` | the signed headers of a root-path JSON `POST` at `timestamp` (`YYYYMMDDTHHMMSSZ`); deterministic, sends nothing |
| `request_json(config, service, target, body)` | signs at the current time, sends, and reads the reply |
| `dynamodb_get_item(config, body)` | `request_json` for service `dynamodb`, target `DynamoDB_20120810.GetItem` |
| `error_of(caught)` | the typed error a call raised, read back from what `pcall` caught; `nil` for anything else |
| `null` | JSON `null` in a reply |

`config` is a table of `endpoint` (`http://host[:port]` or `https://host[:port]`, no path), `region`, `access_key` and
`secret_key`, and optionally `session_token` (temporary credentials: sent as `x-amz-security-token` and signed), `timeout`
(seconds for the whole request, 5 by default) and `content_type` (`application/x-amz-json-1.0` by default;
`application/x-amz-json-1.1` for the APIs that use it). A field that is misspelt or of the wrong type is refused as a
wrong argument, with its place. `body` is the serialized request, a string or a buffer, sent byte for byte. Pass an explicit
endpoint and region. The generated declarations are [`types/aws.d.luau`](types/aws.d.luau).

**What a call gives back** (the Luau client's contract):

| the server | the call |
|---|---|
| answers 2xx | `reply, status`: the JSON body as plain Luau values (objects are tables, arrays are sequences that stay arrays when written out again, `null` is `aws.null`) |
| answers any other status, a 3xx too (redirects are not followed) | `nil, status, text`: the status and the body as the server sent it, byte for byte |
| cannot be reached, times out, loses the connection, answers something that is not HTTP, or answers 2xx with a body that is not JSON | **raises** a typed error; the config, timestamp or arguments being refused raises one too |

A raised error is a table: `kind` (`invalid_input`, `connect`, `tls`, `timed_out`, `too_large`, `connection_lost`,
`bad_response`, `invalid_response` or `other`), `message`, `op`, and what the kind carries (`limit` for `timed_out`,
`max_body` for `too_large`, `reason`). `aws.error_of(caught)` reads one back:

```luau
local ok, caught = pcall(aws.dynamodb_get_item, config, body)
if not ok then
    local err = aws.error_of(caught)
    if err and err.kind == "timed_out" then
        -- retry
    end
    error(caught)
end
```

A request is **blocking**: a native module cannot yield, so a call blocks the script until the response is complete or
`timeout` passes (connecting is bounded by 10 s, and the body is read whole, 64 MiB at most). Other coroutines of the same
script do not run meanwhile. Requests run on a runtime of the module's own (two threads, started on the first call), over
[`neoc-net`](https://github.com/flying-dice/neoc/tree/v0.3.0/crates/neoc-net), the client under `@neoc/http`; a Lua state
keeps its idle connections for reuse.

**Credentials.** Pass them by injection (an environment variable the app reads, a secret store): the module reads none
itself. It never logs or returns `secret_key`. `sign_json` returns the signed headers on purpose, and its
`authorization` carries the **access key id** (`Credential=<access_key>/...`) and `x-amz-security-token` carries the
session token when the config has one, so treat that result as sensitive and do not log it. The tests and examples use
only public example credentials (`test`/`test` and the AWS documentation's `AKIDEXAMPLE`), against loopback servers.

## Migrating from the Luau client

Releases `v0.1.0` and `v0.1.1` of this repository are a Luau file, `aws.luau`, that needs `lib:http`, `lib:chrono`,
`lib:hash`, `lib:hmac` and `lib:hex` in the app manifest. The native module keeps its three functions, the signing and
the status contract; what changes for a caller:

| | Luau client (`v0.1.0`, `v0.1.1`) | native `@aws` (0.2.0) |
|---|---|---|
| get it | package `aws.luau` with the app | download the library for the machine ([Get the library](#get-the-library)) |
| require | `require("aws")` (a file) | `require("@aws")` through a `.luaurc` alias |
| grant | `lib:http`, `lib:chrono`, `lib:hash`, `lib:hmac`, `lib:hex` | `aws` (the library's name), and nothing of `lib:` |
| 2xx reply | a `lib:json` handle: `reply:get("Item"):get("id"):get("S")` | plain tables: `reply.Item.id.S` |
| JSON `null` in a reply | read as `nil` | `aws.null` |
| other status | `nil, status, text` | `nil, status, text` (unchanged) |
| transport failure | whatever `lib:http` raised | a typed error: `aws.error_of(caught).kind` |
| a call | asynchronous: other coroutines run while it waits | blocking: it holds the script until the answer or `timeout` |
| config and timestamp | signed as given, whatever they were | checked: a misspelt or mistyped field, an empty or ill-formed region, service or key, a `timeout` that is not positive, or a timestamp that is not `YYYYMMDDTHHMMSSZ` is refused (`invalid_input`) |
| `Host` | what `lib:http` derived from the URL | the endpoint's host and port as written, which is also what is signed |

The signature is byte for byte the Luau client's (and Botocore's, see [Tests](#tests-and-the-reference)): a request signed by
one is accepted wherever the other's is. To migrate: replace `require("aws")` with the alias, change `reply:get(...)`
chains to field reads, handle the raised errors where you handled `lib:http`'s, and replace the five `lib:` grants with
`aws`. The Luau client stays for whoever cannot use a native library (Windows, say): see [Provenance](#provenance).

## Releasing and the older releases

`Cargo.toml`'s `version` is `0.2.0`, the next unused one: the repository's tags `v0.1.0` and `v0.1.1` are the Luau
client's releases, and **their assets stay as they are**; a native release never replaces them. To release:

1. Make sure CI is green on `main` (`kit doctor --strict`, the spec with the bench, both coverage gates and the unit benches).
2. Rehearse the packaging, which publishes nothing: run the `Release` workflow by hand against `main` (`workflow_dispatch`).
   It builds the library for Linux x86-64 and arm64 and macOS arm64 and x86-64, checks each with NeoC v0.3.0's `neoc`, and
   specs each unpacked archive.
3. Tag `v0.2.0` (`git tag v0.2.0 && git push origin v0.2.0`). The workflow attaches
   `neoc-aws-0.2.0-<target>.tar.gz` and its `.sha256` for each target to the GitHub release.
4. A later release changes `version` first, and tags the next unused `v<version>`.

## Provenance

- **The Luau client.** `aws.luau`, its test (`aws.test.lua`) and `example.luau` were this repository's whole content; they
  are in git history (`e3ff7ef`, "Add an asynchronous SigV4 AWS JSON client for NeoC", and `2548bee`, "Read the NeoC HTTP
  response properties"; tags `v0.1.0` and `v0.1.1`). They are kept, unchanged, in [`compat/`](compat/) with their
  `.luaurc` and `neoc.json`, as the compatibility source: the port was written from them, and the bench's Lute reference
  (`bench/bench.lute.luau`) is the same algorithm. Nothing in `compat/` is built, tested or released by CI.
- **The signatures.** Two signature fixtures of the Luau client's test were generated independently with Botocore. The
  native tests use those two and three more, all made by Botocore 1.35.99's `SigV4Auth` offline at a fixed time from public
  example credentials, with the script that makes them
  ([`tests/fixtures/botocore-sigv4.py`](tests/fixtures/botocore-sigv4.py)) beside them
  ([`botocore-sigv4.json`](tests/fixtures/botocore-sigv4.json)). Nothing in the repository contacts AWS.
- **The transport.** NeoC's `neoc-net`, at the tag the module builds against. The HTTP client path follows
  [neoc-vnd-hyper](https://github.com/flying-dice/neoc-vnd-hyper), the native HTTP module.

## Tests and the reference

Every check runs in the neoc module kit (below). What they hold:

- [`features/`](features/): the executable spec, Gherkin run against the built library by the kit. It covers the signatures
  (against Botocore's), the requests (against a service on the loopback interface that the spec starts, and whose requests it
  re-derives the SigV4 signature of independently), every kind of failure, hostile input (header injection, odd endpoints,
  deeply nested and non-UTF-8 replies, the secret key never in a result) and large bodies and replies.
- `src/*_tests.rs`: the unit tests, in-process with Luau embedded, against the same Botocore fixtures and a loopback server
  of their own.
- `benches/units.rs`: instruction counts of `sign_json` against a SHA-256-only floor. A request is not counted there: it is
  a socket, which the bench below times.
- `bench/`: the kit's bench of this module under neoc against **the same SigV4 client written for Lute**
  ([`bench.lute.luau`](bench/bench.lute.luau)): the Luau client's algorithm over Lute's own library (`@lute/crypto`'s SHA-256
  with an HMAC built from it, `@lute/net`'s HTTP client, `@std/json`), since the Luau client itself needs neoc's `lib:`
  modules and cannot run on Lute. Both sides sign at a fixed time and the bench fails if their headers differ; both send
  signed requests to one loopback server ([`bench/server.py`](bench/server.py)) that verifies every signature and answers a
  DynamoDB item or a scan page of about a mebibyte. It is gated at 1.5x the reference's time and warns over 1.1x. On
  linux/arm64, where Lute's published binary is unoptimised, the kit reports it NOT MEASURED instead.

Feature coverage (Rust source lines executed through the Gherkin features) and unit coverage (the same lines through the unit
tests) are measured independently by the kit's two gates. 100% is the aspiration they are held to, not a claim this README
makes about any given commit: read the numbers from the CI run.

## Develop

Every check runs in the neoc module kit, the image of the NeoC version this module builds against, from the repository
root. It builds what it tests and writes reports to `bench/out/`. Native modules do not build on Windows: use Linux, macOS,
or WSL with Docker, and a cache volume of this module's own:

```sh
kit() { docker run --rm -v "$PWD:/work" -v neoc-aws-kit-cache:/cache -e LUTE=/lute -v /path/to/lute-1.0.0:/lute:ro \
        ghcr.io/flying-dice/neoc-module-kit:0.3.0 "$@"; }
kit doctor --strict             # the pins and the DRY rules, as CI checks them; builds nothing
kit spec                        # bench against the Lute reference, then every feature against the built library
kit spec --coverage --no-bench  # feature coverage, through the features alone
kit coverage-units              # unit coverage, through the unit tests alone
kit lint                        # rustfmt's default style and clippy -D warnings
kit units                       # instructions per call
```

`LUTE` is the pinned Lute v1.0.0 release binary (the kit never fetches or builds one). `NEOC_REGENERATE=1 cargo test
--no-default-features --lib` rewrites the declarations after an API change, and `cargo fmt` formats in the style `lint`
checks. Two agent skills come with the repository (`git clone --recurse-submodules`, or `git submodule update --init` in a
clone), linked for Claude Code from `.claude/skills/`: [neoc-module-dev](.agents/skills/neoc-module-dev/SKILL.md) and
[fd-build](.agents/skills/fd-build/SKILL.md).

## NeoC version

This module builds against NeoC v0.3.0, pinned in four places that the kit refuses to see differ: `neoc-module` and
`neoc-module-spec` in `Cargo.toml` (`tag = "v0.3.0"`, locked in `Cargo.lock`; `neoc-net` is the same tag), `ci.yml`
(`native-module-ci.yml@v0.3.0` with `neoc: 0.3.0`), `release.yml` (`native-module-release.yml@v0.3.0` with `neoc: 0.3.0`) and
the kit image (`:0.3.0`). To move to a newer NeoC, change all of them together and run `cargo update -p neoc-module -p
neoc-module-spec -p neoc-net`, then regenerate the declarations and run every check.

## Licence

MIT or Apache-2.0, at your option, as NeoC: [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE).
