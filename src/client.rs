//! The HTTP path under `request_json`: one POST made by `neoc-net` (NeoC's own client, the one under `@neoc/http`), on
//! a runtime this module owns.
//!
//! Why a runtime of its own: a native module is built without mlua's `async` and `send` (module mode refuses both), so
//! a call cannot yield the script's coroutine as the Luau client's `lib:http` did, and the module links its own tokio,
//! which has no reactor in neoc's threads. A call therefore **blocks the calling thread until the response is complete
//! or a limit passes**: `timeout` (5 s unless the config says otherwise) bounds the whole request. The connections'
//! driver tasks run on two worker threads of the module's runtime (`neoc-aws`), started on the first call and kept
//! for the life of the process.

use std::sync::{Arc, OnceLock};

use mlua::{AnyUserData, Lua, UserData};
use neoc_module::mlua;
use neoc_net::{ClientOptions, HttpPool, NetError, Prepared, RequestBody, Spawner};
use tokio::runtime::{Builder, Runtime};

/// A whole response, its body read in full.
pub(crate) struct Full {
    pub status: u16,
    pub body: Vec<u8>,
}

/// The module's runtime, built on the first request.
fn runtime() -> Result<&'static Runtime, NetError> {
    static RUNTIME: OnceLock<Result<Runtime, String>> = OnceLock::new();
    started(&RUNTIME, start)
}

/// The runtime two worker threads drive.
fn start() -> std::io::Result<Runtime> {
    Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("neoc-aws")
        .enable_all()
        .build()
}

/// What `start` made the first time it was asked for: the runtime, or the reason it could not start (a refusal that
/// is kept: the module does not try again).
pub(crate) fn started(
    cell: &'static OnceLock<Result<Runtime, String>>,
    start: fn() -> std::io::Result<Runtime>,
) -> Result<&'static Runtime, NetError> {
    cell.get_or_init(|| start().map_err(|error| error.to_string()))
        .as_ref()
        .map_err(|reason| NetError::Other {
            reason: format!("the HTTP runtime could not start: {reason}"),
        })
}

/// Starts a connection's driver on the module's runtime; the handle is what closes it.
fn spawner(runtime: &Runtime) -> Spawner {
    let handle = runtime.handle().clone();
    Arc::new(move |future| handle.spawn(future).abort_handle())
}

/// Idle connections owned by one Lua state and used only by this module: another state never sees them, and they
/// close with the state. Each request is signed on its own, so no connection carries an identity.
struct ClientPool(HttpPool);

impl UserData for ClientPool {}

impl ClientPool {
    const REGISTRY_KEY: &str = "neoc.aws.client_pool";

    fn of(lua: &Lua) -> mlua::Result<HttpPool> {
        if let Some(value) = lua.named_registry_value::<Option<AnyUserData>>(Self::REGISTRY_KEY)? {
            return Ok(value.borrow::<Self>()?.0.clone());
        }
        let pool = HttpPool::default();
        let value = lua.create_userdata(Self(pool.clone()))?;
        lua.set_named_registry_value(Self::REGISTRY_KEY, value)?;
        Ok(pool)
    }
}

/// POST `body` to `url` with `headers`, and read the whole response, blocking until it is complete or a limit passes.
/// Redirects are not followed: a 3xx is a response like any other.
pub(crate) fn post(
    lua: &Lua,
    url: String,
    body: Vec<u8>,
    headers: Vec<(String, String)>,
    timeout: f64,
) -> Result<Full, NetError> {
    let opts = ClientOptions {
        headers: headers.into_iter().collect(),
        timeout: Some(timeout),
        follow_redirects: false,
        ..ClientOptions::default()
    };
    let prepared = Prepared::new("POST", url, RequestBody::Full(body.into()), &opts)?;
    let pool = ClientPool::of(lua).map_err(|error| NetError::Other {
        reason: error.to_string(),
    })?;
    let runtime = runtime()?;
    let spawn = spawner(runtime);
    let max_body = opts.max_body;
    runtime.block_on(async move {
        let response = pool.send(prepared, &spawn).await?;
        let neoc_net::Response { status, body, .. } = response;
        let body = body.read_all(max_body).await?;
        Ok(Full { status, body })
    })
}

#[cfg(all(test, not(feature = "module")))]
#[path = "client_tests.rs"]
mod tests;
