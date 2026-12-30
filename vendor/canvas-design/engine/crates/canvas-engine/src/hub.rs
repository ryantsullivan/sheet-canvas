//! One engine per project, shared by every canvas plugin whose engine is compatible.
//!
//! Each plugin bundles its own engine binary with only its own modules. The first engine that
//! starts in a project becomes the hub: it serves the page on the public port and writes
//! `.canvas-engine/hub.json`. An engine that starts later reads that file, and when the hub's
//! engine is compatible (the same major and minor version, and the same embed contract) it
//! becomes a spoke: it serves its own kinds on a private loopback port and registers them with the
//! hub, which forwards those kinds' page requests, WebSockets and embeds to it. Each canvas has its
//! own page, at `/k/<kind>/`, and the person opens them all on one port.
//!
//! When the versions do not match, the new engine runs on its own instead, on the next free port,
//! so every canvas keeps working; what is lost until the plugins are updated together is the shared
//! port and embeds between the mismatched canvases.
//!
//! A second session of the same canvas also runs on its own port: the hub already forwards that
//! kind to a running engine. Both sessions work on the same files and merge each other's saves. It
//! joins the hub, or becomes it, once the first session has stopped.
//!
//! A spoke registers again every few seconds, so a hub that lost it gets it back. When the hub
//! stops, the first spoke to notice becomes the hub, on the same port when it is free and with the
//! same page token, so open pages reconnect. An engine built without a canvas page never becomes
//! the hub, since every canvas's links lead there; it joins one when it starts.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use crate::last_page::LastPage;

/// This engine's version. Engines share a hub when their versions are compatible.
pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The version of the embed contract ([`crate::embed`]). It changes only when an [`EmbedRef`],
/// [`EmbedRequest`] or [`EmbedView`] changes shape, and engines share a hub only when it matches. An
/// optional field that an engine without it can leave out safely does not change it.
///
/// [`EmbedRef`]: crate::embed::EmbedRef
/// [`EmbedRequest`]: crate::embed::EmbedRequest
/// [`EmbedView`]: crate::embed::EmbedView
pub const EMBED_CONTRACT: u32 = 2;

/// True when an engine of version `other` can share a hub with this one: the same major and
/// minor version (`0.3.1` and `0.3.7` share; `0.3.1` and `0.4.0` do not).
pub fn compatible(other: &str) -> bool {
    major_minor(other).is_some() && major_minor(other) == major_minor(ENGINE_VERSION)
}

fn major_minor(version: &str) -> Option<(u64, u64)> {
    let mut parts = version.split(['.', '-', '+']);
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

/// What the hub writes for other engines. The file is readable by its owner only.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HubInfo {
    pub engine_version: String,
    pub embed_contract: u32,
    pub pid: u32,
    /// When that process started, where the system gives its id to another one soon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<u64>,
    pub port: u16,
    /// The page token. A spoke that takes over keeps it, so open pages keep working.
    pub token: String,
    /// The secret spokes send to register. Never sent to a page.
    pub secret: String,
}

impl HubInfo {
    fn runs(&self) -> bool {
        crate::os::still_runs(self.pid, self.started)
    }
}

/// The folder shared by every engine in a project.
pub fn hub_dir(root: &Path) -> PathBuf {
    root.join(".canvas-engine")
}

pub fn read_hub(root: &Path) -> Option<HubInfo> {
    serde_json::from_slice(&std::fs::read(hub_dir(root).join("hub.json")).ok()?).ok()
}

pub fn write_hub(root: &Path, info: &HubInfo) -> std::io::Result<()> {
    let dir = hub_dir(root);
    std::fs::create_dir_all(&dir)?;
    crate::lock::ensure_gitignore(&dir)?;
    crate::lock::write_private(&dir.join("hub.json"), info)
}

/// Claim the hub role: write `hub.json` only if no other live engine holds it. The check and the
/// write happen under an exclusive lock on `.canvas-engine/hub.lock`, so of two engines that start
/// together only one becomes the hub. A file left by a stopped engine is replaced. Returns false
/// when another engine holds the role. The lock is awaited for two seconds at most; where the
/// filesystem has no file locks, or the lock is held longer, the claim goes ahead without it.
pub fn claim_hub(root: &Path, info: &HubInfo) -> std::io::Result<bool> {
    let dir = hub_dir(root);
    std::fs::create_dir_all(&dir)?;
    let lock = crate::os::open_lock(&dir.join("hub.lock"))?;
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let locked = loop {
        match lock.try_lock() {
            Ok(()) => break true,
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => break false,
        }
    };
    let result = match read_hub(root) {
        Some(h) if h.pid != std::process::id() && h.runs() => Ok(false),
        _ => write_hub(root, info).map(|()| true),
    };
    if locked {
        let _ = lock.unlock();
    }
    result
}

/// Remove `hub.json` if it still names this process.
pub fn remove_hub(root: &Path) {
    if read_hub(root).is_some_and(|h| h.pid == std::process::id()) {
        let _ = std::fs::remove_file(hub_dir(root).join("hub.json"));
    }
}

/// A spoke registered with this hub.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Spoke {
    pub kinds: Vec<String>,
    /// The spoke's process, so another one that gets its port later is not taken for it.
    pub pid: u32,
    /// When that process started, where the system gives its id to another one soon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<u64>,
    pub port: u16,
    /// The spoke's own token, sent on every forwarded request.
    pub token: String,
    pub engine_version: String,
    pub embed_contract: u32,
    /// The kinds whose canvas answers for its files ([`crate::files`]). An engine from before that says
    /// nothing here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<crate::files::Offer>,
}

impl Spoke {
    fn runs(&self) -> bool {
        crate::os::still_runs(self.pid, self.started)
    }
}

/// The registration a spoke posts to the hub.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Register {
    pub secret: String,
    pub spoke: Spoke,
}

/// The spokes a hub forwards to, by kind.
#[derive(Default)]
pub struct Spokes {
    by_kind: Mutex<HashMap<String, Spoke>>,
}

impl Spokes {
    /// The spokes whose process still runs, by kind. The others are forgotten.
    fn running(&self) -> std::sync::MutexGuard<'_, HashMap<String, Spoke>> {
        let mut map = self.by_kind.lock().unwrap();
        map.retain(|_, s| s.runs());
        map
    }

    pub fn register(&self, spoke: Spoke) {
        let mut map = self.by_kind.lock().unwrap();
        for kind in &spoke.kinds {
            map.insert(kind.clone(), spoke.clone());
        }
    }

    /// Register a spoke unless another one holds one of its kinds; then return the port of that one.
    fn try_register(&self, spoke: &Spoke) -> Result<(), u16> {
        let mut map = self.running();
        let holder = spoke.kinds.iter().filter_map(|k| map.get(k)).find(|s| s.port != spoke.port);
        if let Some(holder) = holder {
            return Err(holder.port);
        }
        for kind in &spoke.kinds {
            map.insert(kind.clone(), spoke.clone());
        }
        Ok(())
    }

    pub fn get(&self, kind: &str) -> Option<Spoke> {
        self.running().get(kind).cloned()
    }

    pub fn kinds(&self) -> Vec<String> {
        let mut kinds: Vec<String> = self.running().keys().cloned().collect();
        kinds.sort();
        kinds
    }

    /// Forget a spoke that no longer answers.
    pub fn remove_port(&self, port: u16) {
        self.by_kind.lock().unwrap().retain(|_, s| s.port != port);
    }
}

pub use crate::os::pid_alive;

/// The kind a request is for, when it is one a spoke may own: `/k/<kind>/…` (its page),
/// `/api/<kind>/…`, `/ws?doc=<kind>:…` and `/api/embed?kind=<kind>` (also `/api/embed/views`).
pub fn request_kind(uri: &Uri) -> Option<String> {
    let path = uri.path();
    let query = uri.query().unwrap_or_default();
    let param = |key: &str| {
        query.split('&').find_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            (k == key).then(|| v.to_string())
        })
    };
    if path == "/ws" {
        let doc = param("doc")?;
        let decoded = doc.replace("%3A", ":").replace("%3a", ":");
        return decoded.split_once(':').map(|(k, _)| k.to_string());
    }
    if path == "/api/embed" || path == "/api/embed/views" {
        return param("kind");
    }
    let rest = path.strip_prefix("/api/").or_else(|| path.strip_prefix("/k/"))?;
    let kind = rest.split('/').next()?;
    (!kind.is_empty()).then(|| kind.to_string())
}

type Client =
    hyper_util::client::legacy::Client<hyper_util::client::legacy::connect::HttpConnector, Body>;

fn client() -> &'static Client {
    static CLIENT: std::sync::OnceLock<Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        hyper_util::client::legacy::Client::builder(hyper_util::rt::TokioExecutor::new())
            .build_http()
    })
}

/// Marks a response from [`forward`] when nothing listens on the spoke's port any more.
#[derive(Clone, Copy)]
pub(crate) struct SpokeStopped;

/// Forward a page request (HTTP or a WebSocket upgrade) to the spoke that owns its kind.
pub async fn forward(spoke: &Spoke, mut request: Request) -> Response {
    let path_and_query =
        request.uri().path_and_query().map(|p| p.as_str().to_string()).unwrap_or_default();
    let Ok(uri) = format!("http://127.0.0.1:{}{}", spoke.port, path_and_query).parse::<Uri>()
    else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let upgrade = request.headers().contains_key(axum::http::header::UPGRADE);
    let incoming = if upgrade { Some(hyper::upgrade::on(&mut request)) } else { None };

    let (mut parts, body) = request.into_parts();
    parts.uri = uri;
    let host = format!("127.0.0.1:{}", spoke.port);
    let headers = &mut parts.headers;
    headers.insert(axum::http::header::HOST, host.parse().unwrap());
    // The spoke checks its own token and its own origin.
    headers.remove(axum::http::header::COOKIE);
    if let Ok(token) = spoke.token.parse() {
        headers.insert("x-canvas-token", token);
    }
    if headers.contains_key(axum::http::header::ORIGIN) {
        headers.insert(axum::http::header::ORIGIN, format!("http://{host}").parse().unwrap());
    }
    let outgoing = Request::from_parts(parts, body);

    let response =
        match tokio::time::timeout(Duration::from_secs(60), client().request(outgoing)).await {
            Ok(Ok(response)) => response,
            Ok(Err(err)) => {
                let message = "That canvas is not answering. It may have stopped.";
                let mut response = (StatusCode::BAD_GATEWAY, message).into_response();
                if err.is_connect() {
                    response.extensions_mut().insert(SpokeStopped);
                }
                return response;
            }
            Err(_) => {
                let message = "That canvas is taking too long to answer. Try again.";
                return (StatusCode::GATEWAY_TIMEOUT, message).into_response();
            }
        };

    if let (Some(incoming), StatusCode::SWITCHING_PROTOCOLS) = (incoming, response.status()) {
        let (parts, body) = response.into_parts();
        let mut outgoing_response = Response::from_parts(parts.clone(), Body::empty());
        let upstream = hyper::upgrade::on(Response::from_parts(parts, body));
        tokio::spawn(async move {
            let (Ok(client_io), Ok(upstream_io)) = (incoming.await, upstream.await) else { return };
            let mut a = hyper_util::rt::TokioIo::new(client_io);
            let mut b = hyper_util::rt::TokioIo::new(upstream_io);
            let _ = tokio::io::copy_bidirectional(&mut a, &mut b).await;
        });
        outgoing_response.headers_mut().remove(axum::http::header::CONTENT_LENGTH);
        return outgoing_response;
    }
    let (parts, body) = response.into_parts();
    Response::from_parts(parts, Body::new(body))
}

/// How a hub answered a registration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registered {
    Yes,
    /// The hub answered and refused: an incompatible engine, a wrong secret, or a kind that it or a running
    /// spoke holds.
    Refused,
    /// No answer, or a server error.
    NoAnswer,
}

/// Post a registration to the hub on `port`.
pub async fn register_with(port: u16, register: &Register) -> Registered {
    let body = serde_json::to_vec(register).unwrap_or_default();
    let request = Request::builder()
        .method("POST")
        .uri(format!("http://127.0.0.1:{port}/_engine/register"))
        .header(axum::http::header::HOST, format!("127.0.0.1:{port}"))
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(Body::from(body));
    let Ok(request) = request else { return Registered::NoAnswer };
    match tokio::time::timeout(Duration::from_secs(5), client().request(request)).await {
        Ok(Ok(r)) if r.status().is_success() => Registered::Yes,
        Ok(Ok(r)) if r.status().is_client_error() => Registered::Refused,
        _ => Registered::NoAnswer,
    }
}

/// Ask an engine's health endpoint on `port`. Returns its engine version when it answers.
pub async fn health(port: u16) -> Option<String> {
    health_of(port).await?.get("engineVersion").and_then(|v| v.as_str()).map(str::to_string)
}

/// The port and token of the home page that the project's hub has, when that is another engine that this
/// one could share an address with.
pub(crate) async fn home_of_hub(engine: &crate::Engine) -> Option<(u16, String)> {
    let hub = read_hub(&engine.config.root).filter(|h| h.pid != std::process::id() && h.runs())?;
    let health = health_of(hub.port).await?;
    let version = health.get("engineVersion")?.as_str()?;
    let home = health.get("home").and_then(|home| home.as_bool()).unwrap_or(false);
    (home && hub_compatible(&hub, version)).then_some((hub.port, hub.token))
}

/// All that the health endpoint on `port` says.
async fn health_of(port: u16) -> Option<serde_json::Value> {
    let request = Request::builder()
        .uri(format!("http://127.0.0.1:{port}/healthz"))
        .header(axum::http::header::HOST, format!("127.0.0.1:{port}"))
        .body(Body::empty())
        .ok()?;
    let response =
        tokio::time::timeout(Duration::from_secs(3), client().request(request)).await.ok()?.ok()?;
    if !response.status().is_success() {
        return None;
    }
    use http_body_util::BodyExt;
    let bytes = response.into_body().collect().await.ok()?.to_bytes();
    serde_json::from_slice(&bytes).ok()
}

/// How this engine took part in the project's hub.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// It serves the port that every canvas's page is on.
    Hub,
    /// It serves its kinds through another engine's page.
    Spoke,
    /// It serves its own page on its own port: the hub is incompatible or already has this kind,
    /// or this engine has no page and waits for a hub to join.
    Alone,
}

impl std::fmt::Display for Role {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Role::Hub => "hub",
            Role::Spoke => "sharing another canvas's page",
            Role::Alone => "on its own port",
        })
    }
}

/// Join the project's hub, or become it, and start serving pages.
pub async fn start(engine: &Arc<crate::Engine>) -> anyhow::Result<Role> {
    let root = engine.config.root.clone();
    // When another engine claims the hub between our read and our claim, read again and join it.
    for _ in 0..3 {
        match live_hub(&root).await {
            Some((hub, version)) if hub_compatible(&hub, &version) => {
                return join(engine, hub).await;
            }
            Some(_) => return go_alone(engine).await,
            None if !engine.has_page() => return go_alone(engine).await,
            None => {}
        }
        // The page this project had before, so one still open finds it again.
        let last = LastPage::read(&root, engine.config.port_set());
        let again = match &last {
            Some(page) => match bind_again(&root, page.port).await {
                // Another engine started together with this one and is the hub now.
                Again::Hub => continue,
                Again::Bound(listener) => Some((listener, page.token.clone())),
                Again::Taken => None,
            },
            None => None,
        };
        // Whatever has the old port may have heard the old token, so another port gets a new one.
        let kept = again.is_some();
        let (listener, token) = match again {
            Some(again) => again,
            None => {
                (crate::http::bind(engine.config.default_port).await?, engine.token().to_string())
            }
        };
        let port = listener.local_addr()?.port();
        if claim_hub(&root, &hub_info(engine, port, token.clone()))? {
            if !kept {
                LastPage::keep(&root, engine.config.port_set(), port, &token);
            }
            engine.set_addr(listener.local_addr()?);
            engine.set_public(port, token);
            serve(engine, listener);
            return Ok(Role::Hub);
        }
        // Another engine won the claim; give it a moment to answer, then join it.
        drop(listener);
        for _ in 0..20 {
            if read_hub(&root).is_some_and(|h| h.runs()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    go_alone(engine).await
}

enum Again {
    Bound(tokio::net::TcpListener),
    /// Another engine became the hub meanwhile.
    Hub,
    Taken,
}

/// Bind the port the page had before. The engine that had it may still be stopping, and one that
/// started together with this one may be about to claim the hub, so this tries for half a second.
async fn bind_again(root: &Path, port: u16) -> Again {
    for _ in 0..10 {
        if let Ok(listener) = tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            return Again::Bound(listener);
        }
        if read_hub(root).is_some_and(|h| h.pid != std::process::id() && h.runs()) {
            return Again::Hub;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Again::Taken
}

/// The project's hub, when one is running and answers, with the version it reports.
async fn live_hub(root: &Path) -> Option<(HubInfo, String)> {
    let hub = read_hub(root).filter(|h| h.pid != std::process::id() && h.runs())?;
    // A hub that has just claimed the role may not answer for a moment.
    for _ in 0..10 {
        if let Some(version) = health(hub.port).await {
            return Some((hub, version));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    None
}

fn hub_compatible(hub: &HubInfo, version: &str) -> bool {
    compatible(version) && compatible(&hub.engine_version) && hub.embed_contract == EMBED_CONTRACT
}

/// Serve this engine on its own port, beside an incompatible hub or before there is one.
async fn go_alone(engine: &Arc<crate::Engine>) -> anyhow::Result<Role> {
    let listener = crate::http::bind(engine.config.default_port).await?;
    engine.set_addr(listener.local_addr()?);
    serve(engine, listener);
    if !engine.has_page() {
        watch_hub(engine.clone(), None, None);
    }
    Ok(Role::Alone)
}

/// Serve this engine's page on a port of its own and return the port. An engine without a page
/// keeps the port it has.
async fn serve_own_page(engine: &Arc<crate::Engine>) -> std::io::Result<u16> {
    if !engine.has_page() {
        return Ok(engine.addr().map(|a| a.port()).unwrap_or(0));
    }
    let listener = crate::http::bind(engine.config.default_port).await?;
    let port = listener.local_addr()?.port();
    engine.add_port(port);
    serve(engine, listener);
    Ok(port)
}

async fn join(engine: &Arc<crate::Engine>, hub: HubInfo) -> anyhow::Result<Role> {
    let listener = crate::http::bind(0).await?;
    engine.set_addr(listener.local_addr()?);
    serve(engine, listener);
    engine.set_public(hub.port, hub.token.clone());
    if register_with(hub.port, &registration(engine, &hub.secret)).await == Registered::Refused {
        let own = serve_own_page(engine).await?;
        engine.set_public(own, engine.token().to_string());
        watch_hub(engine.clone(), Some(hub), Some(own));
        return Ok(Role::Alone);
    }
    // When the hub gave no answer, the watch registers again.
    watch_hub(engine.clone(), Some(hub), None);
    Ok(Role::Spoke)
}

/// Join a hub described by `hub`, skipping the checks on its process (for tests that run the hub
/// and the spoke in one process).
#[doc(hidden)]
pub async fn start_spoke_for_test(
    engine: &Arc<crate::Engine>,
    hub: HubInfo,
) -> anyhow::Result<Role> {
    join(engine, hub).await
}

fn serve(engine: &Arc<crate::Engine>, listener: tokio::net::TcpListener) {
    let mut router = crate::http::router(engine.clone());
    if let Ok(addr) = listener.local_addr() {
        router = router.layer(axum::Extension(crate::http::ServedPort(addr.port())));
    }
    tokio::spawn(async move {
        let service = router.into_make_service_with_connect_info::<std::net::SocketAddr>();
        if let Err(err) = axum::serve(listener, service).await {
            crate::log!("canvas page server stopped: {err}");
        }
    });
}

fn hub_info(engine: &crate::Engine, port: u16, token: String) -> HubInfo {
    HubInfo {
        engine_version: ENGINE_VERSION.to_string(),
        embed_contract: EMBED_CONTRACT,
        pid: std::process::id(),
        started: crate::os::started(std::process::id()),
        port,
        token,
        secret: engine.hub_secret().to_string(),
    }
}

fn registration(engine: &crate::Engine, secret: &str) -> Register {
    let port = engine.addr().map(|a| a.port()).unwrap_or(0);
    Register {
        secret: secret.to_string(),
        spoke: Spoke {
            kinds: engine.modules.iter().map(|m| m.kind().to_string()).collect(),
            pid: std::process::id(),
            started: crate::os::started(std::process::id()),
            port,
            token: engine.token().to_string(),
            engine_version: ENGINE_VERSION.to_string(),
            embed_contract: EMBED_CONTRACT,
            files: crate::files::offers(engine),
        },
    }
}

/// How often a spoke registers with its hub again.
pub(crate) const CHECK_EVERY: Duration = Duration::from_secs(3);

/// Every few seconds, register with the project's hub again: with the same one, in case it lost
/// this spoke, or with a new one. While the hub refuses, links lead to this engine's own page
/// (`own_page` is its port, once there is one). When the hub has stopped, take over, unless this
/// engine has no page.
fn watch_hub(engine: Arc<crate::Engine>, mut hub: Option<HubInfo>, mut own_page: Option<u16>) {
    tokio::spawn(async move {
        // Checks in a row on which the stopped hub's port was taken by something else.
        let mut port_taken = 0;
        loop {
            tokio::time::sleep(CHECK_EVERY).await;
            // The registration carries secrets, so it goes only to a running engine that hub.json
            // names, never to whatever has a stopped hub's port now.
            let current = read_hub(&engine.config.root).filter(|h| h.runs());
            let ours = |h: &HubInfo| h.pid == std::process::id();
            if current.as_ref().is_some_and(|h| ours(h) && engine.ports().contains(&h.port)) {
                return; // We are the hub now.
            }
            // A stopped engine can have left a file with the process id we have now.
            if let Some(current) = current.filter(|h| !ours(h)) {
                match register_with(current.port, &registration(&engine, &current.secret)).await {
                    Registered::Yes => engine.set_public(current.port, current.token.clone()),
                    Registered::Refused => {
                        // An incompatible hub, or one that has this kind.
                        if own_page.is_none() {
                            own_page = serve_own_page(&engine).await.ok();
                        }
                        let Some(own) = own_page else { continue };
                        if engine.public_page().0 != own {
                            engine.set_public(own, engine.token().to_string());
                            let name = &engine.config.name;
                            crate::log!("{name} canvas: {} at {}", Role::Alone, engine.link(""));
                        }
                    }
                    Registered::NoAnswer => {}
                }
                hub = Some(current);
                port_taken = 0;
                continue;
            }
            let Some(known) = &hub else { continue };
            // hub.json can be gone while the hub still runs.
            if known.runs() && health(known.port).await.is_some() {
                continue;
            }
            if !engine.has_page() {
                // Wait for the next hub, with links that no longer name the stopped one.
                let own = engine.addr().map(|a| a.port()).unwrap_or(0);
                engine.set_public(own, engine.token().to_string());
                hub = None;
                continue;
            }
            let hub = known;
            // The hub has stopped: serve its port with its token, so open pages reconnect. When
            // the port is taken, another spoke has probably won; it shows up in hub.json by the
            // next check. If it is still taken then and nobody claimed the hub, take the next
            // free port instead.
            let listener = match tokio::net::TcpListener::bind(("127.0.0.1", hub.port)).await {
                Ok(listener) => listener,
                Err(_) if port_taken == 0 => {
                    port_taken += 1;
                    continue;
                }
                Err(_) => match crate::http::bind(hub.port).await {
                    Ok(listener) => listener,
                    Err(_) => continue,
                },
            };
            port_taken = 0;
            let Ok(addr) = listener.local_addr() else { continue };
            // On another port no open page can follow, and what has the old one may have heard the
            // old token.
            let moved = addr.port() != hub.port;
            let token = if moved { engine.token().to_string() } else { hub.token.clone() };
            let info = hub_info(&engine, addr.port(), token.clone());
            if !claim_hub(&engine.config.root, &info).unwrap_or(false) {
                continue;
            }
            engine.add_port(addr.port());
            serve(&engine, listener);
            if moved {
                LastPage::keep(&engine.config.root, engine.config.port_set(), addr.port(), &token);
            }
            engine.set_public(addr.port(), token);
            crate::log!("{} canvas is now the hub on port {}", engine.config.name, addr.port());
            return;
        }
    });
}

/// The hub's side of `/_engine/register`.
pub async fn accept_registration(engine: &crate::Engine, register: Register) -> StatusCode {
    let secret_ok = register.secret.len() == engine.hub_secret().len()
        && register
            .secret
            .bytes()
            .zip(engine.hub_secret().bytes())
            .fold(0u8, |a, (x, y)| a | (x ^ y))
            == 0;
    if !secret_ok {
        return StatusCode::FORBIDDEN;
    }
    let spoke = register.spoke;
    if !compatible(&spoke.engine_version) || spoke.embed_contract != EMBED_CONTRACT {
        return StatusCode::CONFLICT;
    }
    if spoke.kinds.iter().any(|k| engine.module(k).is_some()) {
        return StatusCode::CONFLICT;
    }
    // The first running engine of a kind keeps it; one that has stopped makes way.
    while let Err(holder) = engine.spokes.try_register(&spoke) {
        // A busy engine may be slow to answer, but its port still takes connections.
        if tokio::net::TcpStream::connect(("127.0.0.1", holder)).await.is_ok() {
            return StatusCode::CONFLICT;
        }
        engine.spokes.remove_port(holder);
    }
    StatusCode::NO_CONTENT
}

/// Post JSON to an address of a spoke, and return its JSON answer. `None` when it fails or takes long.
pub(crate) async fn post(
    spoke: &Spoke,
    path: &str,
    body: &serde_json::Value,
) -> Option<serde_json::Value> {
    let body = Body::from(body.to_string());
    ask("POST", spoke.port, &spoke.token, path, body).await
}

/// The JSON that the engine with this port and token has at `path`. `None` when it fails or takes long.
pub(crate) async fn get((port, token): &(u16, String), path: &str) -> Option<serde_json::Value> {
    ask("GET", *port, token, path, Body::empty()).await
}

async fn ask(
    method: &str,
    port: u16,
    token: &str,
    path: &str,
    body: Body,
) -> Option<serde_json::Value> {
    use http_body_util::BodyExt;
    let host = format!("127.0.0.1:{port}");
    let request = Request::builder()
        .method(method)
        .uri(format!("http://{host}{path}"))
        .header(axum::http::header::HOST, &host)
        .header(axum::http::header::ORIGIN, format!("http://{host}"))
        .header("x-canvas-token", token)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(body)
        .ok()?;
    let answer = async {
        let response = client().request(request).await.ok()?;
        let bytes = response.status().is_success().then_some(response)?.into_body();
        serde_json::from_slice(&bytes.collect().await.ok()?.to_bytes()).ok()
    };
    tokio::time::timeout(Duration::from_secs(10), answer).await.ok()?
}

/// Ask the engine with this port and token to draw an embed of a kind this one does not hold.
pub async fn embed_at(
    (port, token): (u16, String),
    reference: &crate::embed::EmbedRef,
    width: f64,
    height: f64,
) -> Option<crate::embed::EmbedView> {
    let enc = crate::encode_query;
    let mut path = format!(
        "/api/embed?kind={}&src={}&w={width}&h={height}",
        enc(&reference.kind),
        enc(&reference.src)
    );
    if let Some(view) = &reference.view {
        path.push_str(&format!("&view={}", enc(view)));
    }
    let request = Request::builder()
        .uri(format!("http://127.0.0.1:{port}{path}"))
        .header(axum::http::header::HOST, format!("127.0.0.1:{port}"))
        .header("x-canvas-token", token)
        .body(Body::empty())
        .ok()?;
    let response = tokio::time::timeout(Duration::from_secs(30), client().request(request))
        .await
        .ok()?
        .ok()?;
    use http_body_util::BodyExt;
    let bytes = response.into_body().collect().await.ok()?.to_bytes();
    serde_json::from_slice(&bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_minor_is_compatible() {
        let (major, minor) = major_minor(ENGINE_VERSION).unwrap();
        assert!(compatible(&format!("{major}.{minor}.99")));
        assert!(!compatible(&format!("{major}.{}.0", minor + 1)));
        assert!(!compatible("garbage"));
    }

    #[test]
    fn kinds_come_from_paths_and_queries() {
        let kind = |u: &str| request_kind(&u.parse().unwrap());
        assert_eq!(kind("/api/sheet/cells").as_deref(), Some("sheet"));
        assert_eq!(kind("/ws?doc=deck%3Adecks/a.deck").as_deref(), Some("deck"));
        assert_eq!(kind("/ws?doc=doc:notes/a.md").as_deref(), Some("doc"));
        assert_eq!(kind("/api/embed?kind=motion&src=a").as_deref(), Some("motion"));
        assert_eq!(kind("/k/sheet/assets/app.js").as_deref(), Some("sheet"));
        assert_eq!(kind("/k/sheet").as_deref(), Some("sheet"));
        assert_eq!(kind("/k/"), None);
        assert_eq!(kind("/assets/app.js"), None);
    }
}
