//! The shared local engine of the canvas plugins.
//!
//! One process does everything a canvas needs on the person's machine: it is the stdio MCP server
//! that Claude Code starts from a plugin's `.mcp.json`, it serves the canvas page and its WebSocket
//! on 127.0.0.1, it keeps one live Yjs document per open file (with autosave and a file watcher),
//! and it renders SVG to PNG so Claude can look at its work without a browser.
//!
//! A canvas plugs in as a [`Module`] that owns one kind of file: it lists its MCP tools, answers
//! their calls, adds its own HTTP routes under `/api/<kind>`, says how its documents load from and
//! save to disk ([`Persist`]), and draws blocks of its files for other canvases to embed
//! ([`embed`]). Each plugin builds its own binary from this library and the modules it ships, and
//! calls [`run`]. An engine built with several modules opens each kind of file side by side.

/// Write a line to stderr. Unlike `eprintln!` it never panics when stderr is closed, as it is once
/// the terminal or the client has gone.
macro_rules! log {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}
pub(crate) use log;

pub mod ai;
mod args;
pub mod asks;
pub mod changes;
pub mod color;
mod committed;
pub mod docs;
pub mod embed;
pub mod files;
mod found;
mod given;
pub mod home;
pub mod http;
pub mod hub;
pub mod kits;
mod last_page;
pub mod links;
pub mod lock;
pub mod mcp;
pub mod os;
pub mod process;
pub mod render;
mod seen;
#[cfg(feature = "testing")]
pub mod testing;
pub mod tools;
pub mod views;

use std::future::IntoFuture;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

pub use async_trait::async_trait;
pub use axum;
pub use docs::{DocStore, LiveDoc, Persist, Presence, doc_key, split_key};
pub use embed::{EmbedRef, EmbedRequest, EmbedView};
pub use files::{About, Can, Files, Place, Waiting, place_for};
pub use found::Passage;
pub use links::{How, Use, link_target};
pub use render::Fonts;
pub use serde_json;
pub use tools::{Content, Hints, Module, ToolError, ToolOutput, ToolSpec};
pub use views::ViewSpec;
pub use yrs;

/// What a plugin tells the engine about itself.
#[derive(Clone, Debug)]
pub struct EngineConfig {
    /// The plugin's name, such as `deck-canvas`. Used in the MCP server info, the lock file and
    /// environment variable names (`DECK_CANVAS_PORT`).
    pub name: String,
    /// The plugin's version.
    pub version: String,
    /// The build id (a release number or commit), shown by `--version` and kept in the lock file.
    pub build: String,
    /// The port tried first for the canvas page. The next free port is used if it is taken.
    pub default_port: u16,
    /// The project the canvas works in (usually `CLAUDE_PROJECT_DIR`).
    pub root: PathBuf,
    /// The git-ignored folder inside `root` for runtime state, such as `.deck-canvas`.
    pub state_dir: PathBuf,
    /// The folder of the built canvas page (index.html and its assets), if there is one.
    pub web_dir: Option<PathBuf>,
    /// Instructions returned to the MCP client on `initialize`.
    pub instructions: String,
}

impl EngineConfig {
    /// The port the environment asks for (`<NAME>_PORT`), if it does.
    fn port_set(&self) -> Option<u16> {
        std::env::var(format!("{}_PORT", self.env_prefix())).ok()?.parse().ok()
    }

    /// A config for `name` with values read from the environment the way plugins set them up:
    /// `<NAME>_ROOT` (falling back to `CLAUDE_PROJECT_DIR`, then the current folder),
    /// `<NAME>_PORT` and `<NAME>_WEB`.
    pub fn from_env(name: &str, version: &str, build: &str, default_port: u16) -> Self {
        let prefix = env_prefix(name);
        let root = std::env::var_os(format!("{prefix}_ROOT"))
            .or_else(|| std::env::var_os("CLAUDE_PROJECT_DIR"))
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let port = std::env::var(format!("{prefix}_PORT"))
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(default_port);
        let web_dir = std::env::var_os(format!("{prefix}_WEB")).map(PathBuf::from);
        let state_dir = root.join(format!(".{name}"));
        Self {
            name: name.to_string(),
            version: version.to_string(),
            build: build.to_string(),
            default_port: port,
            root,
            state_dir,
            web_dir,
            instructions: String::new(),
        }
    }

    /// `deck-canvas` becomes `DECK_CANVAS`.
    pub fn env_prefix(&self) -> String {
        env_prefix(&self.name)
    }
}

fn env_prefix(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' })
        .collect()
}

/// Everything a module can reach while it answers a tool call or an HTTP request.
pub struct Engine {
    pub config: EngineConfig,
    pub modules: Vec<Arc<dyn Module>>,
    pub docs: Arc<DocStore>,
    pub fonts: Fonts,
    token: String,
    addr: std::sync::OnceLock<SocketAddr>,
    /// Ports this engine serves pages on (its own, and the hub's after a takeover).
    ports: std::sync::Mutex<Vec<u16>>,
    /// When this engine is a spoke: the hub's port and page token, used in links.
    public: std::sync::Mutex<Option<(u16, String)>>,
    /// The kinds other engines serve through this one, when it is the hub.
    pub spokes: hub::Spokes,
    /// The secret spokes must send to register with this engine.
    hub_secret: String,
    /// Whether the client shows pages in the conversation, which it says when it connects.
    shows_views: std::sync::atomic::AtomicBool,
    /// What the home page of all files shows, when this engine serves it.
    pub(crate) home: home::Home,
    /// What is written in the files of this engine's canvases, once someone looked for something.
    pub(crate) texts: Arc<tokio::sync::Mutex<found::Texts>>,
}

impl Engine {
    /// A new engine with a fresh random token, holding one or more modules. Each module must own
    /// a different kind of file, and tool names must be unique across modules.
    pub fn new(
        config: EngineConfig,
        modules: Vec<Arc<dyn Module>>,
        fonts: Fonts,
    ) -> anyhow::Result<Arc<Self>> {
        let mut persist = std::collections::HashMap::new();
        let mut tools = std::collections::HashSet::new();
        for module in &modules {
            if persist.insert(module.kind().to_string(), module.persist()).is_some() {
                anyhow::bail!("two modules own the `{}` kind", module.kind());
            }
            for tool in module.tools() {
                if !tools.insert(tool.name.clone()) {
                    anyhow::bail!("two modules offer a tool named `{}`", tool.name);
                }
            }
        }
        Ok(Arc::new(Self {
            docs: Arc::new(
                DocStore::new(persist)
                    .in_project(config.root.clone())
                    .locking_in(hub::hub_dir(&config.root).join("locks")),
            ),
            modules,
            config,
            fonts,
            token: random_token(),
            addr: std::sync::OnceLock::new(),
            ports: std::sync::Mutex::new(Vec::new()),
            public: std::sync::Mutex::new(None),
            spokes: hub::Spokes::default(),
            hub_secret: random_token(),
            shows_views: Default::default(),
            home: home::Home::default(),
            texts: Arc::default(),
        }))
    }

    /// Whether the client shows pages in the conversation. See [`views`].
    pub fn shows_views(&self) -> bool {
        self.shows_views.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The token the canvas page needs. Anyone holding the link can open the canvas.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// The address the page server listens on, once it has started.
    pub fn addr(&self) -> Option<SocketAddr> {
        self.addr.get().copied()
    }

    /// A link to the canvas page, such as
    /// `http://127.0.0.1:4418/k/deck/?token=…&doc=deck:decks/q1.deck`.
    /// `query` is added after the token, already encoded. A spoke's page is on its hub's port.
    pub fn link(&self, query: &str) -> String {
        let (port, token) = self.public_page();
        // Without a page of its own, all this engine can lead to is the hub's.
        let page = match self.modules.first() {
            Some(module) if self.has_page() => format!("k/{}/", module.kind()),
            _ => String::new(),
        };
        let mut link = format!("http://127.0.0.1:{port}/{page}?token={token}");
        if !query.is_empty() {
            link.push('&');
            link.push_str(query.trim_start_matches(['?', '&']));
        }
        link
    }

    /// The port and token of the page people open: the hub's when this engine is a spoke.
    pub fn public_page(&self) -> (u16, String) {
        if let Some((port, token)) = self.public.lock().unwrap().clone() {
            return (port, token);
        }
        let port = self.addr().map(|a| a.port()).unwrap_or(self.config.default_port);
        (port, self.token.clone())
    }

    /// True when `token` opens this engine's pages (its own token, or the hub's after a takeover).
    pub fn token_matches(&self, token: &str) -> bool {
        let eq = |a: &str, b: &str| {
            a.len() == b.len()
                && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
        };
        eq(token, &self.token)
            || self.public.lock().unwrap().as_ref().is_some_and(|(_, t)| eq(token, t))
    }

    /// Whether this build has a canvas page to serve.
    pub fn has_page(&self) -> bool {
        self.config.web_dir.as_ref().is_some_and(|web| web.join("index.html").is_file())
    }

    /// What keeps this build's page from working on another canvas's hub, if anything does.
    fn page_problem(&self) -> Option<String> {
        let index = self.config.web_dir.as_ref()?.join("index.html");
        let html = std::fs::read_to_string(index).ok()?;
        let address = http::root_address(&html)?;
        Some(format!(
            "the canvas page names {address} from the root of the server, where another canvas's \
             files can be. Build it with relative addresses (in Vite, `base: './'`)"
        ))
    }

    /// The ports this engine serves pages on.
    pub fn ports(&self) -> Vec<u16> {
        self.ports.lock().unwrap().clone()
    }

    pub(crate) fn hub_secret(&self) -> &str {
        &self.hub_secret
    }

    pub(crate) fn set_addr(&self, addr: SocketAddr) {
        let _ = self.addr.set(addr);
        self.add_port(addr.port());
    }

    pub(crate) fn add_port(&self, port: u16) {
        let mut ports = self.ports.lock().unwrap();
        if !ports.contains(&port) {
            ports.push(port);
        }
    }

    pub(crate) fn set_public(&self, port: u16, token: String) {
        *self.public.lock().unwrap() = Some((port, token));
    }
}

fn random_token() -> String {
    use rand::Rng;
    let bytes: [u8; 24] = rand::rng().random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Encode a value for a URL query.
pub fn encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Run the engine: handle `--version`, `--check-kit` and `--self-check`, join the project's hub or become it
/// (see [`hub`]), then serve MCP on stdin and stdout until the client closes stdin or the process
/// is told to stop (SIGTERM, SIGINT or SIGHUP). Either way, unsaved edits are saved first.
pub async fn run(engine: Arc<Engine>) -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!(
            "{} {} (build {}, engine {}, embed contract {})",
            engine.config.name,
            engine.config.version,
            engine.config.build,
            hub::ENGINE_VERSION,
            hub::EMBED_CONTRACT
        );
        return Ok(());
    }
    if let Some(at) = args.iter().position(|a| a == "--check-kit") {
        let folder = args.get(at + 1).ok_or_else(|| {
            anyhow::anyhow!("--check-kit needs the folder of a kit, such as kits/acme-brand")
        })?;
        let (kit, check) = kits::check_kit(std::path::Path::new(folder));
        for (kind, found) in [("error", &check.errors), ("warning", &check.warnings)] {
            found.iter().for_each(|message| println!("{kind}: {message}"));
        }
        anyhow::ensure!(check.ok(), "the kit in {folder} needs fixing before a canvas can use it");
        let name = kit.map(|kit| format!("{} {}", kit.id, kit.version)).unwrap_or_default();
        println!("ok {name}");
        return Ok(());
    }
    if args.iter().any(|a| a == "--self-check") {
        if let Some(problem) = engine.page_problem() {
            anyhow::bail!(problem);
        }
        let listener = http::bind(0).await?;
        let addr = listener.local_addr()?;
        engine.set_addr(addr);
        let server = tokio::spawn(
            axum::serve(
                listener,
                http::router(engine.clone())
                    .into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .into_future(),
        );
        let ok = http::self_check(addr).await;
        server.abort();
        anyhow::ensure!(ok, "the page server did not answer on {addr}");
        let page = if engine.has_page() { "" } else { ", with no canvas page to check" };
        println!("ok {} {} on {addr}{page}", engine.config.name, engine.config.version);
        return Ok(());
    }

    let stop = os::stop_signal()?;
    let serve = async {
        let role = hub::start(&engine).await?;
        let _lock = lock::LockFile::write(&engine).ok();
        log!("{} canvas ({}): {}", engine.config.name, role, engine.link(""));
        if let Some(problem) = engine.page_problem() {
            log!("{} canvas: {problem}", engine.config.name);
        }
        for module in &engine.modules {
            module.start(&engine).await;
        }
        mcp::serve_stdio(engine.clone()).await
    };
    let result = tokio::select! {
        result = serve => Some(result),
        () = stop => None,
    };
    // Nothing hurries an engine whose session has let go of it.
    let limit =
        if result.is_some() { std::time::Duration::from_secs(10) } else { os::SIGNAL_TIMEOUT };
    if tokio::time::timeout(limit, engine.docs.flush_all()).await.is_err() {
        log!("{} canvas: stopped before every document was saved", engine.config.name);
    }
    for module in &engine.modules {
        if tokio::time::timeout(limit, module.stop(&engine)).await.is_err() {
            log!(
                "{} canvas: the {} module did not stop in time",
                engine.config.name,
                module.kind()
            );
        }
    }
    hub::remove_hub(&engine.config.root);
    match result {
        Some(result) => result,
        // Stdin is still open, and the runtime would wait for the read on it to end.
        None => std::process::exit(0),
    }
}
