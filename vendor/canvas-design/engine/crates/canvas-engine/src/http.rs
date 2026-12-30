//! The canvas page server on 127.0.0.1: the page and its assets, the live-document WebSocket,
//! the embed endpoint and each module's routes, behind a token and Host and Origin checks.
//!
//! Each canvas's page is at `/k/<kind>/`, so a hub can serve the pages of all its canvases side by
//! side; `/` is the page of the engine that has the port.
//!
//! The page link carries the token (`/k/deck/?token=…`). The first load sets it as an HttpOnly,
//! SameSite=Strict cookie, so the page's own requests carry it without putting it in scripts.
//! Browsers share cookies between the ports of a host, so the cookie's name has the page's port in
//! it and two projects stay signed in side by side.
//! Requests must name an allowed host: `127.0.0.1`, `localhost` or `[::1]` on the engine's port, or
//! one listed in `<NAME>_ALLOWED_HOSTS` or `CANVAS_ALLOWED_HOSTS` (comma separated; `*.example.dev`
//! allows every subdomain), for a cloud dev environment that forwards the port under its own host.
//! WebSocket upgrades and every request that changes something must also send an allowed Origin.

use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::ws::{CloseFrame, Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio::net::TcpListener;
use yrs::sync::awareness::AwarenessUpdate;
use yrs::sync::{Message, MessageReader, SyncMessage};
use yrs::updates::decoder::{Decode, DecoderV1};
use yrs::updates::encoder::{Encode, Encoder, EncoderV1};
use yrs::{ReadTxn, Transact, Update};

use crate::Engine;
use crate::ai::THE_AI;
use crate::docs::peer_origin;
use crate::embed::EmbedRef;

/// The port of the listener a request came in on. It stays the same while the engine moves between
/// its own page and a hub's, and behind a forwarded host.
#[derive(Clone, Copy)]
pub(crate) struct ServedPort(pub u16);

/// The name of the cookie for the page on `port`.
fn cookie_name(port: u16) -> String {
    format!("canvas_token_{port}")
}

/// Bind 127.0.0.1 on `port`, or the next free port within twenty, or any free port.
pub async fn bind(port: u16) -> std::io::Result<TcpListener> {
    if port != 0 {
        for p in port..port.saturating_add(20) {
            if let Ok(listener) = TcpListener::bind(("127.0.0.1", p)).await {
                return Ok(listener);
            }
        }
    }
    TcpListener::bind(("127.0.0.1", 0)).await
}

/// The whole router.
pub fn router(engine: Arc<Engine>) -> Router {
    let mut api: Router = Router::new()
        .route("/embed", get(embed))
        .route("/embed/views", get(embed_views))
        .with_state(engine.clone())
        .nest(
            "/home",
            crate::files::shared_routes(engine.clone())
                .merge(crate::home::routes(engine.clone()))
                .merge(crate::asks::routes(engine.clone()))
                .merge(crate::given::routes(engine.clone())),
        );
    for module in &engine.modules {
        let mut routes = module.routes(engine.clone());
        if module.files().is_some() {
            routes = routes.nest("/home", crate::files::routes(engine.clone(), module.kind()));
        }
        api = api.nest(&format!("/{}", module.kind()), routes);
    }
    Router::new()
        .route("/healthz", get(healthz))
        .route("/_engine/register", axum::routing::post(register))
        .route("/ws", get(ws))
        .nest_service("/api", api)
        .fallback(get(page))
        .layer(middleware::from_fn_with_state(engine.clone(), guard))
        .with_state(engine)
}

async fn healthz(State(engine): State<Arc<Engine>>) -> impl IntoResponse {
    axum::Json(json!({
        "ok": true,
        "name": engine.config.name,
        "version": engine.config.version,
        "build": engine.config.build,
        "engineVersion": crate::hub::ENGINE_VERSION,
        "embedContract": crate::hub::EMBED_CONTRACT,
        "kinds": engine.modules.iter().map(|m| m.kind()).collect::<Vec<_>>(),
        "spokeKinds": engine.spokes.kinds(),
        "home": crate::home::has_page(),
    }))
}

async fn register(
    State(engine): State<Arc<Engine>>,
    axum::Json(body): axum::Json<crate::hub::Register>,
) -> StatusCode {
    crate::hub::accept_registration(&engine, body).await
}

// ---------------------------------------------------------------------------------------------
// Security

async fn guard(State(engine): State<Arc<Engine>>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let ports = engine.ports();
    let allowed = allowed_hosts(&engine.config.env_prefix());
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or_default();
    if !ports.iter().any(|p| host_allowed(host, *p, &allowed)) {
        return deny(
            StatusCode::FORBIDDEN,
            "This host is not allowed. Add it to the allowed hosts setting.",
        );
    }
    let path = request.uri().path().to_string();
    // Health is public; registration checks its own secret and comes only from loopback.
    if path == "/healthz" || path == "/_engine/register" {
        let peer_loopback = request
            .extensions()
            .get::<axum::extract::ConnectInfo<SocketAddr>>()
            .is_none_or(|info| info.0.ip().is_loopback());
        if path == "/_engine/register" && (!host.starts_with("127.0.0.1:") || !peer_loopback) {
            return deny(StatusCode::FORBIDDEN, "Registration comes from this machine only.");
        }
        return next.run(request).await;
    }

    let query_token = request.uri().query().and_then(|q| query_value(q, "token"));
    let cookie = cookie_name(
        request.extensions().get::<ServedPort>().map_or_else(|| engine.public_page().0, |p| p.0),
    );
    let cookie_token = cookie_value(headers, &cookie);
    let header_token =
        headers.get("x-canvas-token").and_then(|h| h.to_str().ok()).map(str::to_string);
    let token_ok = [query_token.as_deref(), cookie_token.as_deref(), header_token.as_deref()]
        .into_iter()
        .flatten()
        .any(|t| engine.token_matches(t));
    if !token_ok {
        return lost(&request, StatusCode::UNAUTHORIZED, &NO_KEY, None);
    }

    let changes = request.method() != Method::GET && request.method() != Method::HEAD;
    let upgrade = headers.get(header::UPGRADE).is_some();
    if changes || upgrade {
        let origin = headers.get(header::ORIGIN).and_then(|h| h.to_str().ok()).unwrap_or_default();
        let origin_host = origin.split("://").nth(1).unwrap_or_default();
        if !ports.iter().any(|p| host_allowed(origin_host, *p, &allowed)) {
            return deny(StatusCode::FORBIDDEN, "This page's origin is not allowed.");
        }
    }

    // Set the cookie only from a query token that is itself right and plain, so a stale or
    // crafted link never replaces a good cookie or adds cookie attributes.
    let set_cookie = query_token
        .as_deref()
        .is_some_and(|q| engine.token_matches(q) && q.chars().all(|c| c.is_ascii_alphanumeric()))
        && cookie_token != query_token
        // A hub sends its own header, and sets its own cookie.
        && header_token.is_none();
    let cookie_value = query_token.clone().unwrap_or_default();
    // Kinds another engine serves go to that engine.
    let elsewhere =
        crate::hub::request_kind(request.uri()).filter(|kind| engine.module(kind).is_none());
    // The home page is of no kind: whichever engine is the hub has it.
    let elsewhere = elsewhere.filter(|kind| kind != "home");
    let home_of_kind = path.starts_with("/api/") && path.split('/').nth(3) == Some("home");
    let missing = elsewhere.is_some() && home_of_kind;
    let spoke = match elsewhere {
        Some(kind) if home_of_kind || path.starts_with("/k/") => spoke_soon(&engine, &kind).await,
        Some(kind) => engine.spokes.get(&kind),
        None => None,
    };
    if missing && spoke.is_none() {
        let message = format!(
            "Its canvas is not running in this project. Ask {THE_AI} to open the file, then try again."
        );
        return deny(StatusCode::NOT_FOUND, &message);
    }
    let mut response = match spoke {
        Some(spoke) => {
            let port = spoke.port;
            let response = crate::hub::forward(&spoke, request).await;
            // Only a spoke that has stopped is forgotten. One slow or failed request is not a sign
            // of that.
            if response.extensions().get::<crate::hub::SpokeStopped>().is_some() {
                engine.spokes.remove_port(port);
            }
            response
        }
        None => next.run(request).await,
    };
    if changes && (home_of_kind || path.starts_with("/api/home/")) {
        engine.home.acted();
    }
    if set_cookie {
        let cookie = format!("{cookie}={cookie_value}; Path=/; HttpOnly; SameSite=Strict");
        if let Ok(value) = HeaderValue::from_str(&cookie) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
    response
}

/// The spoke that has `kind`. A hub that has just taken over knows its spokes only once each has
/// registered again, so this waits a little longer than that takes: a page reloaded in between has
/// nothing on it that would try again.
async fn spoke_soon(engine: &Engine, kind: &str) -> Option<crate::hub::Spoke> {
    let deadline = tokio::time::Instant::now() + crate::hub::CHECK_EVERY + Duration::from_secs(1);
    loop {
        let spoke = engine.spokes.get(kind);
        if spoke.is_some() || tokio::time::Instant::now() >= deadline {
            return spoke;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn deny(status: StatusCode, message: &str) -> Response {
    (status, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], message.to_string())
        .into_response()
}

/// Hosts allowed besides loopback, from `<PREFIX>_ALLOWED_HOSTS` and `CANVAS_ALLOWED_HOSTS`.
pub fn allowed_hosts(prefix: &str) -> Vec<String> {
    [format!("{prefix}_ALLOWED_HOSTS"), "CANVAS_ALLOWED_HOSTS".to_string()]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .flat_map(|v| v.split(',').map(|s| s.trim().to_ascii_lowercase()).collect::<Vec<_>>())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Whether a `Host` header value (`name` or `name:port`) is allowed.
pub fn host_allowed(host: &str, port: u16, allowed: &[String]) -> bool {
    let host = host.trim().to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    for loopback in ["127.0.0.1", "localhost", "[::1]"] {
        if host == format!("{loopback}:{port}") {
            return true;
        }
    }
    let name = strip_port(&host);
    allowed.iter().any(|entry| {
        if let Some(suffix) = entry.strip_prefix("*.") {
            name.ends_with(&format!(".{suffix}"))
        } else {
            entry == &host || entry == name
        }
    })
}

fn strip_port(host: &str) -> &str {
    if host.starts_with('[') {
        return host.split(']').next().map(|h| &host[..h.len() + 1]).unwrap_or(host);
    }
    host.rsplit_once(':')
        .filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit()))
        .map(|(h, _)| h)
        .unwrap_or(host)
}

fn query_value(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len()
                && bytes[i + 1].is_ascii_hexdigit()
                && bytes[i + 2].is_ascii_hexdigit() =>
            {
                let hex = [bytes[i + 1], bytes[i + 2]];
                // Both bytes are ASCII hex digits, so this always parses.
                let b = u8::from_str_radix(std::str::from_utf8(&hex).unwrap_or("00"), 16)
                    .unwrap_or(b'%');
                out.push(b);
                i += 3;
                continue;
            }
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get_all(header::COOKIE).iter().filter_map(|h| h.to_str().ok()).find_map(|cookies| {
        cookies.split(';').find_map(|c| {
            let (k, v) = c.trim().split_once('=')?;
            (k == name).then(|| v.to_string())
        })
    })
}

// ---------------------------------------------------------------------------------------------
/// The page's content security policy. Scripts come only from the page's own folder;
/// `'wasm-unsafe-eval'` lets them compile WebAssembly (a canvas runs its model there) without
/// allowing `eval`, and connections (the live-document WebSocket included) go only to the page's
/// own origin, so nothing can fetch code to compile from anywhere else.
pub const CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; img-src 'self' data: blob:; media-src 'self' blob:; style-src 'self' 'unsafe-inline'; font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

/// [`CSP`], and the origins that the modules serve frames from. An origin that could add to the policy
/// is left out.
fn content_security_policy(engine: &Engine) -> String {
    let origins: Vec<_> = engine.modules.iter().flat_map(|module| module.frame_origins()).collect();
    let is_plain = |origin: &&String| {
        !origin.is_empty()
            && origin.bytes().all(|b| b.is_ascii_alphanumeric() || b":/.-[]*".contains(&b))
    };
    let origins: Vec<_> = origins.iter().filter(is_plain).map(String::as_str).collect();
    if origins.is_empty() {
        return CSP.to_string();
    }
    format!("{CSP}; frame-src 'self' {}", origins.join(" "))
}

// The page

/// What a person reads who followed a link that leads nowhere.
struct Lost {
    title: &'static str,
    about: &'static str,
    /// What to say in Claude Code, where that helps.
    say: Option<&'static str>,
}

const NO_KEY: Lost = Lost {
    title: "This link has no key, or an old one",
    about: "The canvas gets a new key each time it starts, and the key is part of the link. Your files \
            are safe. Open the whole link that you got last, or ask for a new one.",
    say: Some("Open the canvas again and give me the new link."),
};

const NOT_RUNNING: Lost = Lost {
    title: "This canvas is not running",
    about: "Nothing in this project has it open at the moment. Your files are safe. Ask for \
            the file in Claude Code, then try once more.",
    say: Some("Open my file in the canvas again."),
};

const NOT_HERE: Lost = Lost {
    title: "This page is not here",
    about: "The link may be old, or mistyped. Your files are safe.",
    say: None,
};

/// A page for a person who followed a link that leads nowhere, in place of the canvas's own page. It has
/// a way to all files, or else to the same address again: the browser leaves the cookie out when the
/// link stands on another site, and sends it from here. What a page loads for itself gets plain words.
fn lost(request: &Request, status: StatusCode, lost: &Lost, all_files: Option<String>) -> Response {
    let reads = request.headers().get(header::ACCEPT).and_then(|v| v.to_str().ok());
    if !reads.is_some_and(|v| v.contains("text/html")) {
        return deny(status, &format!("{}. {}", lost.title, lost.about));
    }
    let button = if all_files.is_some() { "All files" } else { "Try again" };
    let to = all_files.unwrap_or_else(|| without_token(request.uri()));
    let say = lost.say.map(|say| format!("<p class=\"say\">Say in Claude Code: <q>{say}</q></p>"));
    let html = include_str!("lost.html")
        .replace("{title}", lost.title)
        .replace("{about}", lost.about)
        .replace("{say}", &say.unwrap_or_default())
        .replace("{button}", button)
        // The last, since it comes from the request.
        .replace("{to}", &escaped(&to));
    let headers = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CONTENT_SECURITY_POLICY, CSP),
    ];
    (status, headers, html).into_response()
}

/// The address on this server without its key, which is not the right one.
fn without_token(uri: &axum::http::Uri) -> String {
    // Two slashes at the start would lead to another server.
    let path = uri.path().trim_start_matches(['/', '\\']);
    let query = uri.query().unwrap_or_default().split('&');
    let kept: Vec<_> =
        query.filter(|q| !q.is_empty() && q.split('=').next() != Some("token")).collect();
    let mark = if kept.is_empty() { "" } else { "?" };
    format!("/{path}{mark}{}", kept.join("&"))
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

async fn page(State(engine): State<Arc<Engine>>, request: Request) -> Response {
    if let Some(file) = request.uri().path().strip_prefix("/k/home")
        && crate::home::has_page()
    {
        if file.is_empty() {
            let query = request.uri().query().map(|q| format!("?{q}")).unwrap_or_default();
            return axum::response::Redirect::temporary(&format!("/k/home/{query}"))
                .into_response();
        }
        if let Some(file) = file.strip_prefix('/') {
            return crate::home::page(&request, file).unwrap_or_else(|| {
                lost(&request, StatusCode::NOT_FOUND, &NOT_HERE, Some("/k/home/".into()))
            });
        }
    }
    let Some(web) = engine.config.web_dir.clone() else {
        return deny(StatusCode::NOT_FOUND, "This build has no canvas page.");
    };
    let path = request.uri().path();
    let file = if path == "/k" || path.starts_with("/k/") {
        let (kind, file) = path[2..].trim_start_matches('/').split_once('/').unzip();
        let kind = kind.unwrap_or_else(|| path[2..].trim_start_matches('/'));
        if engine.module(kind).is_none() {
            let home = crate::home::has_page().then(|| "/k/home/".to_string());
            return lost(&request, StatusCode::NOT_FOUND, &NOT_RUNNING, home);
        }
        match file {
            // The page names its files relative to its folder, so the address has to end in `/`.
            None => {
                let query = request.uri().query().map(|q| format!("?{q}")).unwrap_or_default();
                let to = format!("/k/{kind}/{query}");
                return axum::response::Redirect::temporary(&to).into_response();
            }
            Some("") => web.join("index.html"),
            Some(file) => match safe_join(&web, file).filter(|p| p.is_file()) {
                Some(file) => file,
                None => {
                    let all = Some(format!("/k/{kind}/"));
                    return lost(&request, StatusCode::NOT_FOUND, &NOT_HERE, all);
                }
            },
        }
    } else {
        match safe_join(&web, path.trim_start_matches('/')).filter(|p| p.is_file()) {
            Some(file) => file,
            None if path == "/" => web.join("index.html"),
            // The page would open without its files, which it names relative to its folder.
            None => {
                let home = if crate::home::has_page() { "/k/home/" } else { "/" };
                return lost(&request, StatusCode::NOT_FOUND, &NOT_HERE, Some(home.into()));
            }
        }
    };
    match tokio::fs::read(&file).await {
        Ok(bytes) => {
            let is_index = file.file_name().is_some_and(|n| n == "index.html");
            let cache = if is_index { "no-store" } else { "public, max-age=31536000, immutable" };
            Response::builder()
                .header(header::CONTENT_TYPE, mime(&file))
                .header(header::CACHE_CONTROL, cache)
                .header("x-content-type-options", "nosniff")
                .header("referrer-policy", "no-referrer")
                .header("content-security-policy", content_security_policy(&engine))
                .body(Body::from(bytes))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        Err(_) => deny(StatusCode::NOT_FOUND, "The canvas page is missing from this build."),
    }
}

/// The first address in a page's `index.html` that starts at the root of the server, such as
/// `/assets/app.js`. Under a hub, that address leads to another canvas's files.
pub fn root_address(html: &str) -> Option<&str> {
    ["src=", "href="].iter().find_map(|name| {
        html.match_indices(name).find_map(|(at, _)| {
            let value = html[at + name.len()..].trim_start_matches(['"', '\'']);
            let end = value.find(['"', '\'', ' ', '>']).unwrap_or(value.len());
            let value = &value[..end];
            (value.starts_with('/') && !value.starts_with("//")).then_some(value)
        })
    })
}

/// Join a URL path onto a folder, refusing anything that climbs out of it.
pub fn safe_join(root: &Path, path: &str) -> Option<PathBuf> {
    let mut out = root.to_path_buf();
    for component in Path::new(path).components() {
        match component {
            // On Windows `D:` in the middle of a path leads to another drive.
            Component::Normal(c) if cfg!(windows) && c.to_string_lossy().contains(':') => {
                return None;
            }
            Component::Normal(c) => out.push(c),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

pub(crate) fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

// ---------------------------------------------------------------------------------------------
// Embeds

#[derive(Deserialize)]
struct EmbedQuery {
    kind: String,
    src: String,
    view: Option<String>,
    w: Option<f64>,
    h: Option<f64>,
}

async fn embed(State(engine): State<Arc<Engine>>, Query(q): Query<EmbedQuery>) -> Response {
    let reference = EmbedRef { kind: q.kind, src: q.src, view: q.view };
    let width = q.w.unwrap_or(480.0).clamp(16.0, 8192.0);
    let height = q.h.unwrap_or(270.0).clamp(16.0, 8192.0);
    let mut answer = json!(engine.embed(&reference, width, height).await);
    // Where a page leads someone who wants to see the file itself.
    let kind = crate::files::known_kinds().into_iter().find(|kind| kind.kind == reference.kind);
    if let Some(kind) = kind.filter(|_| crate::docs::is_project_path(&reference.src)) {
        answer["href"] =
            json!(kind.href_at(&reference.src, reference.view.as_deref().unwrap_or("")));
    }
    axum::Json(answer).into_response()
}

#[derive(Deserialize)]
struct ViewsQuery {
    kind: String,
    src: String,
}

async fn embed_views(State(engine): State<Arc<Engine>>, Query(q): Query<ViewsQuery>) -> Response {
    let Some(module) = engine.module(&q.kind).cloned() else {
        return axum::Json(json!({ "views": [], "missing": q.kind })).into_response();
    };
    match module.embed_views(&engine, &q.src).await {
        Ok(views) => axum::Json(json!({ "views": views })).into_response(),
        Err(err) => (StatusCode::BAD_REQUEST, err.0).into_response(),
    }
}

// ---------------------------------------------------------------------------------------------
// Live documents over the y-websocket protocol

#[derive(Deserialize)]
struct WsQuery {
    doc: String,
    /// The [`crate::LiveDoc::life`] of the document that the page has already, when it connects again.
    life: Option<String>,
    /// Given by a page that only shows a part of the document and wants to know when to draw it again.
    watch: Option<String>,
    /// Given by a page that wants to hear when all that it has is in the files. See [`crate::docs::SAVES`].
    saves: Option<String>,
}

/// How a socket is closed when the page has a document that another engine had open, or this one before
/// it. Yjs would add up the two, with every word twice. The page gets the document anew and brings over
/// what was typed while it was away. y-websocket does not connect again after a code from 4400 to 4499.
const ANOTHER_LIFE: u16 = 4409;

/// How often a page hears from the engine when nothing happens. y-websocket takes half a minute of silence
/// for a lost connection. The page could ask by itself, but its timers all but stop while its tab is hidden.
const HERE: Duration = Duration::from_secs(10);

static PEERS: AtomicU64 = AtomicU64::new(1);

async fn ws(
    State(engine): State<Arc<Engine>>,
    Query(q): Query<WsQuery>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let owned = crate::docs::split_key(&q.doc)
        .ok()
        .and_then(|(kind, path)| engine.module(kind).map(|m| m.owns(path)))
        .unwrap_or(false);
    if !owned {
        return deny(StatusCode::NOT_FOUND, "No canvas here opens that file.");
    }
    let live = match engine.docs.open(&q.doc).await {
        Ok(live) => live,
        Err(err) => return deny(StatusCode::NOT_FOUND, &format!("{err:#}")),
    };
    if q.life.is_some_and(|life| life != live.life()) {
        return upgrade.on_upgrade(async |mut socket| {
            let reason = "This document was opened again. Load it anew.".into();
            let close = CloseFrame { code: ANOTHER_LIFE, reason };
            let _ = socket.send(WsMessage::Close(Some(close))).await;
            // Until the page has closed it too, so that it hears why.
            while let Some(Ok(_)) = socket.recv().await {}
        });
    }
    if q.watch.is_some() {
        let live = std::sync::Arc::downgrade(&live);
        return upgrade.on_upgrade(async move |socket| watch(socket, live).await);
    }
    // Claude reads files without a page, so a page means that a person opened it.
    let (at, key) = (engine.clone(), q.doc.clone());
    tokio::task::spawn_blocking(move || at.home.opened(&at.config.root, &key));
    upgrade.on_upgrade(async move |socket| {
        // Given up only after the page has left the document.
        let _shown = engine.docs.show(&q.doc);
        peer(socket, live, q.saves.is_some()).await;
    })
}

/// Tells a page of every change to a document that it does not have open: nothing here stands in the way of
/// deleting it, nor counts as the person opening it. The socket closes once the document is let go.
async fn watch(mut socket: WebSocket, live: std::sync::Weak<crate::LiveDoc>) {
    let Some(mut updates) = live.upgrade().map(|live| live.subscribe()) else { return };
    let mut look = tokio::time::interval(std::time::Duration::from_secs(1));
    let changed = Message::Sync(SyncMessage::Update(Vec::new())).encode_v1();
    loop {
        let message = tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(WsMessage::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => continue,
            },
            update = updates.recv() => match update {
                Ok(b) => b.message.to_vec(),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => changed.clone(),
                Err(_) => break,
            },
            _ = look.tick() => {
                if live.upgrade().is_none_or(|live| live.is_gone()) {
                    break;
                }
                continue;
            }
        };
        if socket.send(WsMessage::Binary(message.into())).await.is_err() {
            return;
        }
    }
    let _ = socket.send(WsMessage::Close(None)).await;
}

async fn peer(socket: WebSocket, live: Arc<crate::LiveDoc>, tells_saves: bool) {
    let id = PEERS.fetch_add(1, Ordering::SeqCst);
    let origin = peer_origin(id);
    let origin_bytes = origin.as_ref().to_vec();
    let (mut sink, mut stream) = socket.split();
    let mut page = live.page();
    let mut unsaved = live.unsaved();
    // Said at the start too.
    unsaved.mark_changed();
    // Deleted while the page was connecting. When it tries again, it hears that there is no such file.
    if live.is_gone() {
        return;
    }

    // Start: our state vector (so the page sends what we lack) and everyone's presence.
    let start = {
        let mut encoder = EncoderV1::new();
        let sv = live.doc().transact().state_vector();
        Message::Sync(SyncMessage::SyncStep1(sv)).encode(&mut encoder);
        if let Ok(update) = live.awareness().update() {
            Message::Awareness(update).encode(&mut encoder);
        }
        encoder.to_vec()
    };
    if sink.send(WsMessage::Binary(start.into())).await.is_err() {
        return;
    }

    // Presence without anyone in it, which changes nothing.
    let here = Message::Awareness(AwarenessUpdate { clients: Default::default() }).encode_v1();
    let mut every = tokio::time::interval(HERE);
    loop {
        tokio::select! {
            _ = every.tick() => {
                if sink.send(WsMessage::Binary(here.clone().into())).await.is_err() {
                    break;
                }
            }
            incoming = stream.next() => {
                let Some(Ok(message)) = incoming else { break };
                let data = match message {
                    WsMessage::Binary(data) => data,
                    WsMessage::Close(_) => break,
                    _ => continue,
                };
                for reply in handle_frame(&live, id, &origin, &data) {
                    if sink.send(WsMessage::Binary(reply.into())).await.is_err() {
                        break;
                    }
                }
            }
            Ok(()) = unsaved.changed(), if tells_saves => {
                let saved = u8::from(!*unsaved.borrow_and_update());
                let message = Message::Custom(crate::docs::SAVES, vec![saved]).encode_v1();
                if sink.send(WsMessage::Binary(message.into())).await.is_err() {
                    break;
                }
            }
            update = page.updates.recv() => {
                match update {
                    Ok(b) if b.origin.as_deref() == Some(origin_bytes.as_slice()) => {}
                    Ok(b) => {
                        if sink.send(WsMessage::Binary(b.message.to_vec().into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        // Too far behind: send the whole state again.
                        let full = live.doc().transact().encode_state_as_update_v1(&Default::default());
                        let message = Message::Sync(SyncMessage::Update(full)).encode_v1();
                        if sink.send(WsMessage::Binary(message.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    }
    // Held throughout, so a page that is back already cannot claim its presence in between.
    let mut owners = live.owners.lock().unwrap();
    for (client, _) in owners.extract_if(|_, owner| *owner == id) {
        live.awareness().remove_state(client);
    }
}

/// Apply one frame from a page and return the replies.
fn handle_frame(
    live: &crate::LiveDoc,
    peer: u64,
    origin: &yrs::Origin,
    data: &[u8],
) -> Vec<Vec<u8>> {
    let mut replies = Vec::new();
    let mut decoder = DecoderV1::new(yrs::encoding::read::Cursor::new(data));
    let mut reader = MessageReader::new(&mut decoder);
    while let Some(Ok(message)) = reader.next() {
        match message {
            Message::Sync(SyncMessage::SyncStep1(sv)) => {
                let update = live.doc().transact().encode_state_as_update_v1(&sv);
                replies.push(Message::Sync(SyncMessage::SyncStep2(update)).encode_v1());
            }
            Message::Sync(SyncMessage::SyncStep2(bytes))
            | Message::Sync(SyncMessage::Update(bytes)) => {
                if let Ok(update) = Update::decode_v1(&bytes) {
                    let mut txn = live.doc().transact_mut_with(origin.clone());
                    let _ = txn.apply_update(update);
                }
            }
            Message::Awareness(mut update) => {
                // A page sends back every state it hears, removals included, so it owns only the
                // ones it brings something new for: taking the others away when it leaves would hide
                // people, and Claude, who are still here.
                let awareness = live.awareness();
                update.clients.remove(&awareness.client_id());
                let mut fresh = Vec::new();
                let mut owners = live.owners.lock().unwrap();
                for (client, entry) in &update.clients {
                    let newer =
                        awareness.meta(*client).is_none_or(|(clock, _)| entry.clock > clock);
                    if newer && &*entry.json != "null" {
                        owners.insert(*client, peer);
                        fresh.push(*client);
                    }
                }
                // Still holding `owners`: a socket closing now must not take away what this brings.
                let _ = awareness.apply_update_with(update, origin.clone());
                drop(owners);
                // y-websocket says that its page is still there every 15 seconds, and takes a
                // connection for dead when it hears nothing for 30, not even that.
                if !fresh.is_empty()
                    && let Ok(heard) = awareness.update_with_clients(fresh)
                {
                    replies.push(Message::Awareness(heard).encode_v1());
                }
            }
            Message::AwarenessQuery => {
                if let Ok(update) = live.awareness().update() {
                    replies.push(Message::Awareness(update).encode_v1());
                }
            }
            Message::Auth(_) | Message::Custom(_, _) => {}
        }
    }
    replies
}

/// Ask our own health endpoint over plain TCP, for `--self-check`.
pub async fn self_check(addr: SocketAddr) -> bool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Ok(mut stream) = tokio::net::TcpStream::connect(addr).await else { return false };
    let request = format!(
        "GET /healthz HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
        addr.port()
    );
    if stream.write_all(request.as_bytes()).await.is_err() {
        return false;
    }
    let mut response = String::new();
    let _ = stream.read_to_string(&mut response).await;
    response.starts_with("HTTP/1.1 200") && response.contains("\"ok\":true")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_hosts_need_the_engine_port() {
        assert!(host_allowed("127.0.0.1:4418", 4418, &[]));
        assert!(host_allowed("localhost:4418", 4418, &[]));
        assert!(!host_allowed("127.0.0.1:9999", 4418, &[]));
        assert!(!host_allowed("evil.example", 4418, &[]));
        assert!(!host_allowed("", 4418, &[]));
    }

    #[test]
    fn allowed_hosts_match_names_and_wildcards() {
        let allowed = vec!["box.example".to_string(), "*.forward.example".to_string()];
        assert!(host_allowed("box.example", 1, &allowed));
        assert!(host_allowed("box.example:443", 1, &allowed));
        assert!(host_allowed("4418-abc.forward.example", 1, &allowed));
        assert!(!host_allowed("forward.example", 1, &allowed));
        assert!(!host_allowed("box.example.evil.example", 1, &allowed));
    }

    #[test]
    fn the_page_may_compile_webassembly_but_never_eval() {
        let scripts = CSP.split(';').map(str::trim).find(|d| d.starts_with("script-src")).unwrap();
        assert_eq!(scripts, "script-src 'self' 'wasm-unsafe-eval'");
        assert!(!CSP.contains("'unsafe-eval'"));
        assert!(CSP.contains("connect-src 'self';"));
    }

    #[test]
    fn safe_join_refuses_climbing() {
        let root = Path::new("/srv/web");
        assert_eq!(safe_join(root, "assets/app.js"), Some(PathBuf::from("/srv/web/assets/app.js")));
        assert_eq!(safe_join(root, "../etc/passwd"), None);
        assert_eq!(safe_join(root, "/etc/passwd"), None);
        assert_eq!(safe_join(root, "x/D:/secret.txt").is_none(), cfg!(windows));
    }

    #[test]
    fn root_addresses_in_a_page_are_found() {
        let page = |src: &str| format!(r#"<a href="//cdn.example/a"></a><script src="{src}">"#);
        assert_eq!(root_address(&page("/assets/app.js")), Some("/assets/app.js"));
        assert_eq!(root_address(&page("./assets/app.js")), None);
        assert_eq!(root_address("<link href=/a.css>"), Some("/a.css"));
    }

    #[test]
    fn percent_decoding_never_splits_a_character() {
        assert_eq!(percent_decode("%€ab"), "%€ab");
        assert_eq!(percent_decode("a%2"), "a%2");
        assert_eq!(percent_decode("%41%zz"), "A%zz");
    }

    #[test]
    fn query_values_are_decoded() {
        assert_eq!(query_value("a=1&token=ab%20c", "token").as_deref(), Some("ab c"));
        let plain = |uri: &'static str| without_token(&axum::http::Uri::from_static(uri));
        assert_eq!(plain("/k/deck/?token=ab&doc=q3&tokens=2"), "/k/deck/?doc=q3&tokens=2");
        assert_eq!(plain("/k/deck/?token=ab"), "/k/deck/");
        assert_eq!(plain("//elsewhere.example/a"), "/elsewhere.example/a");
        assert_eq!(escaped("/?a=1&b=\"<x>"), "/?a=1&amp;b=&quot;&lt;x&gt;");
        assert_eq!(query_value("a=1", "token"), None);
        assert_eq!(percent_decode("%zz%41"), "%zzA");
    }
}
