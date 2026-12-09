//! Unit benches: instructions per call of the module's own functions, counted by callgrind (gungraun), with Luau
//! embedded. Deterministic, so a change of 1% shows. The neoc module kit runs them (`kit units`, and
//! `-- --save-baseline=NAME` / `-- --baseline=NAME` to compare).
//!
//! Signing is what is counted: `sign_json` through the module's C function, over the bodies of bench/workloads.lua (the
//! ones the kit's bench times against the Lute client), and `hash_only`, SHA-256 of the same bytes with nothing else,
//! the floor signing approaches as the body grows. A request is not counted here: its cost is a loopback socket, which
//! the kit's bench times end to end.

use std::hint::black_box;

use gungraun::prelude::*;
use neoc_module::mlua::prelude::*;
use sha2::{Digest, Sha256};

/// A body of bench/workloads.lua, by its size's name.
fn body(size: &str) -> String {
    let lua = Lua::new();
    let workloads: LuaTable = lua
        .load(include_str!("../bench/workloads.lua"))
        .eval()
        .expect("workloads.lua runs");
    let bytes: f64 = workloads
        .get::<LuaTable>("sizes")
        .unwrap()
        .get(size)
        .unwrap();
    workloads
        .get::<LuaFunction>("blob_body")
        .unwrap()
        .call(bytes)
        .unwrap()
}

type Signing = (Lua, LuaFunction, LuaTable, LuaString);

/// A Lua state as neoc sets one up, the module's `sign_json`, a config and the body.
fn signing(text: String) -> Signing {
    let lua = neoc_module::testing::lua();
    let exports = aws::aws(&lua).unwrap();
    let config = lua.create_table().unwrap();
    config.set("endpoint", "http://127.0.0.1:8000").unwrap();
    config.set("region", "us-east-1").unwrap();
    config.set("access_key", "AKIDEXAMPLE").unwrap();
    config
        .set("secret_key", "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY")
        .unwrap();
    let body = lua.create_string(text).unwrap();
    (lua, exports.get("sign_json").unwrap(), config, body)
}

// sign_json: the signed headers of a request, through the module's C function.
#[library_benchmark]
#[bench::small(args = (body("small")), setup = signing)]
#[bench::large(args = (body("large")), setup = signing)]
fn sign_json((lua, sign, config, body): Signing) -> (Lua, LuaTable) {
    let headers: LuaTable = black_box(&sign)
        .call((
            black_box(config),
            "dynamodb",
            "DynamoDB_20120810.PutItem",
            black_box(body),
            "20261204T010203Z",
        ))
        .unwrap();
    (lua, headers)
}

// SHA-256 of the body alone: the floor sign_json approaches as the body grows.
#[library_benchmark]
#[bench::small(body("small").into_bytes())]
#[bench::large(body("large").into_bytes())]
fn hash_only(bytes: Vec<u8>) -> Vec<u8> {
    black_box(Sha256::digest(black_box(&bytes)));
    bytes
}

library_benchmark_group!(name = units, benchmarks = [sign_json, hash_only]);
main!(library_benchmark_groups = units);
