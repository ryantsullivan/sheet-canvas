//! A tiny module for the tests: plain-text notes (`*.note`), one Y.Text per file.
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use canvas_engine::axum::body::Bytes;
use canvas_engine::embed::{EmbedOption, EmbedRef};
use canvas_engine::embed::{EmbedRequest, EmbedView};
use canvas_engine::files::{About, Brings, Brought, Can, Files, Kind, Place, Waiting};
use canvas_engine::links::{How, Use, link_target};
use canvas_engine::tools::arg_str;
use canvas_engine::yrs::{Doc, GetString, Text, Transact};
use canvas_engine::{
    Content, Engine, EngineConfig, Fonts, Hints, Module, Passage, Persist, ToolError, ToolOutput,
    ToolSpec, ViewSpec,
};
use serde_json::{Value, json};

pub struct NotePersist {
    pub root: PathBuf,
    /// Each note's text as last loaded, saved or merged.
    base: Mutex<HashMap<String, String>>,
}

impl NotePersist {
    pub fn new(root: &Path) -> Self {
        Self { root: root.to_path_buf(), base: Default::default() }
    }

    fn set_base(&self, key: &str, text: &str) -> String {
        self.base.lock().unwrap().insert(key.into(), text.into()).unwrap_or_default()
    }
}

impl Persist for NotePersist {
    fn load(&self, key: &str, doc: &Doc) -> anyhow::Result<()> {
        let text = std::fs::read_to_string(self.root.join(key)).unwrap_or_default();
        self.set_base(key, &text);
        let body = doc.get_or_insert_text("body");
        body.insert(&mut doc.transact_mut(), 0, &text);
        Ok(())
    }

    fn save(&self, key: &str, doc: &Doc) -> anyhow::Result<Vec<PathBuf>> {
        let text = doc.get_or_insert_text("body").get_string(&doc.transact());
        let path = self.root.join(key);
        canvas_engine::docs::write_if_changed(&path, text.as_bytes())?;
        self.set_base(key, &text);
        Ok(vec![path])
    }

    fn watch_paths(&self, key: &str) -> Vec<PathBuf> {
        vec![self.root.join(key)]
    }

    fn merge_from_disk(&self, key: &str, doc: &Doc, _changed: &[PathBuf]) -> anyhow::Result<()> {
        let text = std::fs::read_to_string(self.root.join(key)).unwrap_or_default();
        let body = doc.get_or_insert_text("body");
        let mut txn = doc.transact_mut_with(canvas_engine::docs::ORIGIN_DISK);
        // The disk's text, followed by what was added to the note since the base.
        let now = body.get_string(&txn);
        let added = now.strip_prefix(&self.set_base(key, &text)).unwrap_or_default();
        let len = body.len(&txn);
        body.remove_range(&mut txn, 0, len);
        body.insert(&mut txn, 0, &format!("{text}{added}"));
        Ok(())
    }
}

pub struct Notes {
    pub kind: &'static str,
    pub root: PathBuf,
}

#[canvas_engine::async_trait]
impl Module for Notes {
    fn kind(&self) -> &'static str {
        self.kind
    }

    fn owns(&self, path: &str) -> bool {
        path.ends_with(&format!(".{}", self.kind))
    }

    fn persist(&self) -> Arc<dyn Persist> {
        Arc::new(NotePersist::new(&self.root))
    }

    /// The kinds that start with `old` are of a canvas from before the home page.
    fn files(&self) -> Option<&dyn Files> {
        (!self.kind.starts_with("old")).then_some(self)
    }

    fn tools(&self) -> Vec<ToolSpec> {
        vec![
            ToolSpec::new(
                &format!("{}_read", self.kind),
                "Read a note.",
                json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}),
            )
            .titled("Read a note")
            .with_hints(Hints { open_world: Some(false), ..Hints::default() })
            .read_only(),
            ToolSpec::new(
                &format!("{}_append", self.kind),
                "Add text to the end of a note.",
                json!({"type":"object","properties":{"path":{"type":"string"},"text":{"type":"string"}},"required":["path","text"]}),
            ),
            ToolSpec::new(
                &format!("{}_wait", self.kind),
                "Wait for good.",
                json!({"type":"object","properties":{}}),
            )
            .read_only(),
            ToolSpec::new(&format!("{}_show", self.kind), "Show a note.", json!({"type":"object"}))
                .opens(self.kind)
                .read_only(),
            ToolSpec::new(&format!("{}_peek", self.kind), "For the page.", json!({"type":"object"}))
                .for_view()
                .read_only(),
        ]
    }

    /// The tests that need its file write it.
    fn views(&self) -> Vec<ViewSpec> {
        vec![ViewSpec::new(self.kind, "Note", "A note.", "view.html")]
    }

    async fn call(
        &self,
        engine: &Arc<Engine>,
        name: &str,
        args: Value,
    ) -> Result<ToolOutput, ToolError> {
        if name.ends_with("_wait") {
            std::future::pending::<()>().await;
        }
        if canvas_engine::home::wants_everything(&args) {
            let ToolOutput { content, .. } = canvas_engine::home::everything(engine).await;
            let Some(Content::Text(text)) = content.into_iter().next() else { panic!("no text") };
            return Ok(ToolOutput::json(json!({ "text": text })));
        }
        let path = arg_str(&args, "path")?;
        let live = engine.docs.open(&canvas_engine::doc_key(self.kind, path)).await?;
        let body = live.doc().get_or_insert_text("body");
        if name.ends_with("_append") {
            let text = arg_str(&args, "text")?;
            let mut txn = live.doc().transact_mut();
            let len = body.len(&txn);
            body.insert(&mut txn, len, text);
        }
        let text = body.get_string(&live.doc().transact());
        Ok(ToolOutput::json(json!({ "text": text, "link": engine.link("") })))
    }

    async fn start(&self, engine: &Arc<Engine>) {
        std::fs::write(self.root.join(".running"), engine.link("")).unwrap();
    }

    async fn stop(&self, _engine: &Arc<Engine>) {
        let _ = std::fs::remove_file(self.root.join(".running"));
    }

    fn frame_origins(&self) -> Vec<String> {
        vec!["http://127.0.0.1:4500".into(), "http://a.example; script-src *".into()]
    }

    async fn embed(
        &self,
        engine: &Arc<Engine>,
        request: &EmbedRequest,
    ) -> Result<EmbedView, ToolError> {
        if !self.root.join(&request.src).exists() {
            return Err(ToolError::new("There is no such note; make one with write_note"));
        }
        let key = canvas_engine::doc_key(self.kind, &request.src);
        let live = engine.docs.open(&key).await?;
        let text = live.doc().get_or_insert_text("body").get_string(&live.doc().transact());
        if text.starts_with("hidden") {
            return Err(ToolError::new("It has nothing to show yet"));
        }
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}"><text x="4" y="16">{}</text></svg>"#,
            request.width,
            request.height,
            canvas_engine::embed::xml_escape(&text)
        );
        Ok(EmbedView { svg, title: request.src.clone(), live: vec![key], ..EmbedView::default() })
    }

    async fn embed_views(
        &self,
        _engine: &Arc<Engine>,
        _src: &str,
    ) -> Result<Vec<EmbedOption>, ToolError> {
        Ok(vec![EmbedOption { view: "l1".into(), title: "The first line".into() }])
    }
}

/// The first line of a note is its title.
#[canvas_engine::async_trait]
impl Files for Notes {
    fn kind(&self) -> Option<Kind> {
        Some(Kind {
            one: self.kind.into(),
            many: format!("{}s", self.kind),
            canvas: format!("{}-canvas", self.kind),
            endings: vec![format!(".{}", self.kind)],
            link: format!("doc={}:", self.kind),
            ..Kind::default()
        })
    }

    /// The kinds that start with `plain` can hold nothing, and do not say what they use.
    fn can(&self) -> Can {
        Can { show: true, hold: !self.kind.starts_with("plain"), ..Can::ALL }
    }

    /// `[[kind:path#view]]` on a line shows a file, and `(path)` links to one.
    fn uses(&self, _engine: &Engine, path: &str) -> Option<Vec<Use>> {
        if self.kind.starts_with("plain") {
            return None;
        }
        let text = std::fs::read_to_string(self.root.join(path)).ok()?;
        assert!(!text.contains("panic"), "a file that breaks the reader");
        let uses = text.lines().enumerate().filter_map(|(i, line)| {
            let n = i + 1;
            let place = Some(Place { at: format!("l{n}"), words: format!("line {n}") });
            if let Some(block) = line.strip_prefix("[[").and_then(|l| l.strip_suffix("]]")) {
                let (kind, file) = block.split_once(':')?;
                let (path, view) = file.split_once('#').map_or((file, None), |(p, v)| (p, Some(v)));
                let (kind, view) = (Some(kind.into()), view.map(String::from));
                return Some(Use { kind, path: path.into(), view, how: How::Shows, place });
            }
            let link = line.strip_prefix('(')?.strip_suffix(')')?;
            Some(Use { place, ..link_target(path, link)? })
        });
        Some(uses.collect())
    }

    async fn place(
        &self,
        engine: &Arc<Engine>,
        path: &str,
        block: &EmbedRef,
        _drawn: &EmbedView,
    ) -> Result<String, ToolError> {
        let live = engine.docs.open(&canvas_engine::doc_key(self.kind, path)).await?;
        let body = live.doc().get_or_insert_text("body");
        let mut txn = live.doc().transact_mut();
        let view = block.view.iter().map(|view| format!("#{view}")).collect::<String>();
        let len = body.len(&txn);
        body.insert(&mut txn, len, &format!("\n[[{}:{}{view}]]", block.kind, block.src));
        Ok(format!("l{}", body.get_string(&txn).lines().count()))
    }

    fn about(&self, _engine: &Engine, path: &str) -> Option<About> {
        let text = std::fs::read_to_string(self.root.join(path)).ok()?;
        if text == "slow" {
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
        if text.contains("<<<<<<<") {
            let problem = Some("It has both sides of a merge in it.".into());
            return Some(About { problem, ask: Some(format!("Mend {path}.")), ..About::default() });
        }
        let title = text.lines().next().unwrap_or_default().to_string();
        let words = text.split_whitespace().count();
        let size = Some(format!("{words} {}", if words == 1 { "word" } else { "words" }));
        let said = std::fs::read_dir(self.root.join(format!("{path}.canvas/suggestions")));
        let waiting = Waiting { suggestions: said.map_or(0, |all| all.count() as u32), answers: 0 };
        Some(About { title, size, cover: true, waiting, ..About::default() })
    }

    /// Each line is a place. The kinds that start with `quiet` do not say what is in their files.
    fn passages(&self, _engine: &Engine, path: &str) -> Option<Vec<Passage>> {
        if self.kind.starts_with("quiet") {
            return None;
        }
        let text = std::fs::read_to_string(self.root.join(path)).ok()?;
        assert!(!text.contains("<<<<<<<"), "a canvas that fails at a file");
        let place = |n: usize| Place { at: format!("L{n}"), words: format!("line {n}") };
        let text = match text.strip_prefix("from ") {
            Some(other) => std::fs::read_to_string(self.root.join(other)).unwrap_or_default(),
            None => text,
        };
        let lines = text.lines().zip(1..);
        Some(lines.map(|(line, n)| Passage { place: place(n), text: line.into() }).collect())
    }

    /// A file that only says `from data.txt` shows what is in that one.
    fn reads(&self, _engine: &Engine, path: &str) -> Vec<PathBuf> {
        let text = std::fs::read_to_string(self.root.join(path)).unwrap_or_default();
        text.strip_prefix("from ").map(PathBuf::from).into_iter().collect()
    }

    async fn begin(&self, _engine: &Arc<Engine>, title: &str) -> Result<String, ToolError> {
        let name = title.to_lowercase().replace(' ', "-");
        let path = format!("{name}.{}", self.kind);
        let made = std::fs::File::create_new(self.root.join(&path));
        made.and_then(|mut file| std::io::Write::write_all(&mut file, title.as_bytes()))
            .map_err(|_| ToolError::new("Nothing was made: there is one of that name."))?;
        Ok(path)
    }

    /// The kinds that start with `memo` are made of text files too.
    fn brings(&self) -> Option<Brings> {
        self.kind.starts_with("memo").then(|| Brings {
            one: "a text file".into(),
            endings: vec![".txt".into(), ".text".into()],
            largest: 1 << 20,
        })
    }

    async fn bring(
        &self,
        engine: &Arc<Engine>,
        name: &str,
        bytes: Bytes,
    ) -> Result<Brought, ToolError> {
        let path = self.begin(engine, name.split('.').next().unwrap()).await?;
        std::fs::write(self.root.join(&path), &bytes).unwrap();
        Ok(Brought { path, notes: vec!["Its colors did not come along.".into()] })
    }

    async fn rename(&self, engine: &Arc<Engine>, path: &str, title: &str) -> Result<(), ToolError> {
        let key = canvas_engine::doc_key(self.kind, path);
        let live = engine.docs.open(&key).await?;
        {
            let body = live.doc().get_or_insert_text("body");
            let mut txn = live.doc().transact_mut();
            let first = body.get_string(&txn).lines().next().unwrap_or_default().len() as u32;
            body.remove_range(&mut txn, 0, first);
            body.insert(&mut txn, 0, title);
        }
        Ok(engine.docs.flush(&key).await?)
    }

    async fn copy(
        &self,
        engine: &Arc<Engine>,
        _path: &str,
        title: &str,
    ) -> Result<String, ToolError> {
        self.begin(engine, title).await
    }

    fn moved(&self, _engine: &Arc<Engine>, path: &str) {
        let there = self.root.join(path).exists();
        std::fs::write(self.root.join(".moved"), format!("{path} {there}")).unwrap();
    }

    async fn cover(
        &self,
        _engine: &Arc<Engine>,
        path: &str,
        dark: bool,
    ) -> Result<Option<Vec<u8>>, ToolError> {
        let text = std::fs::read_to_string(self.root.join(path)).unwrap_or_default();
        if text == "later" {
            return Err(ToolError::new("It could not be drawn this time."));
        }
        let fill = if dark { "black" } else { "white" };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="5"><rect width="8" height="5" fill="{fill}"/></svg>"#
        );
        let png = canvas_engine::render::svg_to_png(&svg, &Fonts::new(), 1.0)?;
        Ok((!text.is_empty()).then_some(png))
    }
}

/// An engine with a canvas page of its own, and one file beside it.
pub fn engine(root: &Path, kinds: &[&'static str]) -> Arc<Engine> {
    let web = root.join(format!(".web-{}", kinds[0]));
    std::fs::create_dir_all(web.join("assets")).unwrap();
    std::fs::write(web.join("index.html"), format!("<p>{} canvas</p>", kinds[0])).unwrap();
    std::fs::write(web.join("assets/app.js"), format!("// {} page", kinds[0])).unwrap();
    engine_with(root, kinds, Some(web))
}

/// An engine built without a canvas page.
pub fn pageless_engine(root: &Path, kinds: &[&'static str]) -> Arc<Engine> {
    engine_with(root, kinds, None)
}

fn engine_with(root: &Path, kinds: &[&'static str], web: Option<PathBuf>) -> Arc<Engine> {
    let mut config = EngineConfig::from_env("test-canvas", "0.0.1", "test", 0);
    config.root = root.to_path_buf();
    config.state_dir = root.join(".test-canvas");
    config.web_dir = web;
    let modules: Vec<Arc<dyn Module>> = kinds
        .iter()
        .map(|k| Arc::new(Notes { kind: k, root: root.to_path_buf() }) as Arc<dyn Module>)
        .collect();
    Engine::new(config, modules, Fonts::new()).unwrap()
}

pub fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "canvas-engine-{name}-{}-{}",
        std::process::id(),
        rand_suffix()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The time, and a number of its own for each call: the clock of Windows can stand still between two.
fn rand_suffix() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static CALLS: AtomicU32 = AtomicU32::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64;
    format!("{now}-{}", CALLS.fetch_add(1, Ordering::Relaxed))
}

/// GET `path` from the server on `port`, returning the status and the whole response.
pub async fn get(port: u16, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let mut req = format!("GET {path} HTTP/1.1\r\nConnection: close\r\n");
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        req.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).await.unwrap();
    let status = out[9..12].parse().unwrap();
    (status, out)
}

/// Send `method` with a JSON body to the server on `port`, as its own page would, and return the status
/// and the body.
pub async fn ask(port: u16, token: &str, method: &str, path: &str, body: Value) -> (u16, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let body = body.to_string();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{port}\r\n\
         Origin: http://127.0.0.1:{port}\r\nCookie: canvas_token_{port}={token}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    stream.read_to_end(&mut out).await.unwrap();
    let out = String::from_utf8_lossy(&out).into_owned();
    let (head, body) = out.split_once("\r\n\r\n").unwrap();
    (head[9..12].parse().unwrap(), body.to_string())
}

/// A process that does nothing until it is killed.
pub fn waiting_process() -> std::process::Child {
    std::process::Command::new(if cfg!(windows) { "cmd" } else { "cat" })
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap()
}
