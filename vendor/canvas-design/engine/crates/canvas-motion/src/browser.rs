//! The browser path: draws the frames of a scene in headless Chromium, for scenes that the engine
//! cannot draw itself (HTML, films, WebGL). It plays the same player as a page and as the engine.

use std::{
    collections::HashMap,
    ffi::OsString,
    io::{BufRead, BufReader, ErrorKind, PipeReader, PipeWriter, Write, pipe},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc::{Receiver, RecvTimeoutError, channel, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use resvg::tiny_skia::Pixmap;
use serde_json::{Value, json};

use crate::{FontFace, Frame, Frames, Notes, RenderError, Scene, film, render};

const RUNTIME: &str = include_str!("../js/browser-runtime.js");

/// Where Chromium is, besides under the names below on the `PATH`. Chrome comes first, because some
/// systems let only a browser that was installed as a package start its sandbox.
const ADDRESS: &str = "CANVAS_CHROMIUM";
const NAMES: [&str; 6] =
    ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "chrome", "msedge"];

/// Where Windows has them, which does not put them on the `PATH`. Edge comes with Windows.
const PLACES: [&str; 3] = [
    "Google/Chrome/Application/chrome.exe",
    "Chromium/Application/chrome.exe",
    "Microsoft/Edge/Application/msedge.exe",
];

/// Where the page and the scene seem to be. Relative imports need an address to be relative to, deep
/// enough for a few `../`. No such host can exist, and the engine answers for it.
const PAGE: &str = "https://scene.invalid/a/b/c/";
const SCENE: &str = "https://scene.invalid/a/b/c/scene.js";

/// How much of a file goes in one message. The browser hangs up at about 100 MB.
const PART: usize = 24 << 20;

/// How many browsers in a row may lose their graphics on one frame. On a Windows machine that has just
/// started, the first one often does, and the next one does not.
const TRIES: usize = 4;

/// Starts a program that speaks on the third and fourth file it is given, and has it speak on our
/// pipes. That keeps the browser off every port.
#[cfg(unix)]
const START: &str = r#"exec "$0" "$@" 3<&0 4>&1 0</dev/null 1>/dev/null"#;

/// A Chromium on this machine.
#[derive(Clone, Debug)]
pub struct Browser {
    pub program: PathBuf,
    /// How long starting, or one frame, may take.
    pub timeout: Duration,
    /// How many browsers share the frames. Each takes a few hundred megabytes.
    pub workers: usize,
}

impl Browser {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        let processors = thread::available_parallelism().map_or(2, usize::from);
        let program = program.into();
        Self {
            // The browser is started from another folder.
            program: std::path::absolute(&program).unwrap_or(program),
            timeout: Duration::from_secs(30),
            workers: processors.min(4),
        }
    }

    /// The one that `CANVAS_CHROMIUM` names, the first on the `PATH`, one that is installed on Windows,
    /// or the newest that Playwright has fetched. Only looks at files, and starts nothing.
    pub fn find() -> Option<Self> {
        let named = std::env::var_os(ADDRESS).map(PathBuf::from);
        let path = std::env::var_os("PATH").unwrap_or_default();
        let folders: Vec<_> = std::env::split_paths(&path).collect();
        let names = NAMES.map(|name| format!("{name}{}", std::env::consts::EXE_SUFFIX));
        let known = names.iter().flat_map(|name| folders.iter().map(move |it| it.join(name)));
        let homes = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"];
        let homes = homes.into_iter().filter(|_| cfg!(windows)).filter_map(std::env::var_os);
        let homes: Vec<_> = homes.map(PathBuf::from).collect();
        let places = PLACES.iter().flat_map(|place| homes.iter().map(move |it| it.join(place)));
        named
            .into_iter()
            .chain(known)
            .chain(places)
            .chain(playwright())
            .find(|program| program.is_file())
            .map(Self::new)
    }

    /// Draw frames and hand them over in order, as [`Renderer::draw`](crate::Renderer::draw) does.
    pub fn draw(
        &self,
        scene: &Scene,
        frames: &Frames,
        mut each: impl FnMut(Frame) -> Result<(), RenderError>,
    ) -> Result<Notes, RenderError> {
        let size = frames.size(scene)?;
        // A page would leave out a colour that it cannot read, and say nothing.
        scene.background.as_deref().map(render::colour).transpose()?;
        let count = self.workers.clamp(1, frames.range.len().max(1));
        thread::scope(|scope| {
            let start = |at: usize| {
                // Short, so that a browser that is ahead waits instead of filling the memory.
                let (send, drawn) = sync_channel(1);
                scope.spawn(move || {
                    let draw = || -> Result<(), RenderError> {
                        let mut page = Page::open(self, scene, frames)?;
                        for number in frames.range.clone().skip(at).step_by(count) {
                            let mut tries = 1;
                            let pixels = loop {
                                if let Some(pixels) = page.frame(number, frames.fps, size)? {
                                    break pixels;
                                }
                                if tries == TRIES {
                                    let why = "it lost the graphics that WebGL draws with";
                                    return Err(RenderError::Browser(why.into()));
                                }
                                tries += 1;
                                page = page.again(self, scene, frames)?;
                            };
                            // Nobody is listening when the drawing has been given up.
                            if send.send(Ok(Drawn::Frame(pixels))).is_err() {
                                break;
                            }
                        }
                        let _ = send.send(Ok(Drawn::Done(std::mem::take(&mut page.notes))));
                        Ok(())
                    };
                    if let Err(error) = draw() {
                        let _ = send.send(Err(error));
                    }
                });
                drawn
            };
            let drawn: Vec<Receiver<_>> = (0..count).map(start).collect();
            let hear = |at: usize| drawn[at % count].recv().map_err(|_| render::stopped())?;
            for (at, number) in frames.range.clone().enumerate() {
                let Drawn::Frame(pixels) = hear(at)? else { return Err(render::stopped()) };
                each(Frame { number, width: size.0, height: size.1, pixels: &pixels })?;
            }
            let mut notes = Notes::default();
            for at in 0..count {
                let Drawn::Done(more) = hear(at)? else { return Err(render::stopped()) };
                if at == 0 { notes = more } else { notes.add(more) }
            }
            Ok(notes)
        })
    }
}

/// What a browser hands over.
enum Drawn {
    Frame(Vec<u8>),
    Done(Notes),
}

/// A tab with a scene in it, in a browser of its own.
struct Page {
    child: Child,
    stdin: PipeWriter,
    heard: Receiver<Value>,
    /// Why it gave up, in its own words.
    why: Receiver<String>,
    session: Option<String>,
    timeout: Duration,
    next: u64,
    /// The scene and the modules it can import, by the addresses that they seem to have.
    code: HashMap<String, String>,
    notes: Notes,
    /// Whether there has been a frame.
    drawn: bool,
    films: Vec<crate::Reel>,
    /// The film pieces of each element that has some.
    pieces: Vec<(String, Vec<crate::Piece>)>,
    /// The browser's own folder, which goes with it.
    folder: PathBuf,
}

impl Page {
    /// Start a browser and draw the scene in it.
    fn open(browser: &Browser, scene: &Scene, frames: &Frames) -> Result<Self, RenderError> {
        let mut page = Self::start(browser)?;
        page.films = scene.films.clone();
        // One that cannot be read is an error further down.
        let tracks = crate::Timeline::parse(&scene.timeline).unwrap_or_default().tracks;
        let films = tracks.into_iter().filter_map(|(id, track)| Some((id, track.film?)));
        page.pieces = films.collect();
        page.code.insert(SCENE.into(), scene.code.clone());
        let mut modules = HashMap::new();
        for (at, (name, code)) in scene.modules.iter().enumerate() {
            let address = format!("{PAGE}module-{at}.js");
            page.code.insert(address.clone(), code.clone());
            modules.insert(name, address);
        }
        let target = page.ask("Target.createTarget", json!({ "url": "about:blank" }))?;
        let attach = json!({ "targetId": target["targetId"], "flatten": true });
        let attached = page.ask("Target.attachToTarget", attach)?;
        page.session = attached["sessionId"].as_str().map(str::to_owned);
        // Every request comes here.
        page.ask("Fetch.enable", json!({ "patterns": [{ "urlPattern": "http*" }] }))?;
        page.ask("Page.navigate", json!({ "url": PAGE }))?;
        let screen = json!({
            "width": scene.width, "height": scene.height,
            "deviceScaleFactor": frames.scale, "mobile": false,
        });
        page.ask("Emulation.setDeviceMetricsOverride", screen)?;
        let clear = json!({ "color": { "r": 0, "g": 0, "b": 0, "a": 0 } });
        page.ask("Emulation.setDefaultBackgroundColorOverride", clear)?;
        page.ask("Emulation.setTimezoneOverride", json!({ "timezoneId": "UTC" }))?;
        page.ask("Emulation.setLocaleOverride", json!({ "locale": "en-US" }))?;
        page.run(RUNTIME.to_owned())?;
        for (name, data) in &scene.images {
            page.give(&format!("image {name}"), data)?;
        }
        for (at, font) in scene.fonts.iter().enumerate() {
            page.give(&format!("font {at}"), &font.data)?;
        }
        let fonts = scene.fonts.iter().map(
            |FontFace { family, weight, italic, .. }| {
                json!({ "family": family, "weight": weight, "italic": italic })
            },
        );
        let files = json!({
            "modules": modules, "images": scene.images.keys().collect::<Vec<_>>(),
            "fonts": fonts.collect::<Vec<_>>(), "background": scene.background,
        });
        // The scene is drawn as it is at 0 first, and not again for a frame at that time.
        if frames.range.start == 0 {
            page.stills(0.0)?;
        }
        let start = format!("__motion.start({files}, {}, {})", json!(SCENE), scene.input()?);
        page.run(start)?;
        Ok(page)
    }

    /// The same scene in a new browser, which goes on with what this one found out.
    fn again(
        mut self,
        browser: &Browser,
        scene: &Scene,
        frames: &Frames,
    ) -> Result<Self, RenderError> {
        let (notes, drawn) = (std::mem::take(&mut self.notes), self.drawn);
        drop(self);
        let mut page = Self::open(browser, scene, frames)?;
        (page.notes, page.drawn) = (notes, drawn);
        Ok(page)
    }

    fn start(browser: &Browser) -> Result<Self, RenderError> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let folder = loop {
            let count = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("canvas-motion-{}-{count}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            // Only for this user, and not one that is there already, such as from a process that was
            // stopped and had the same number.
            match private(&folder) {
                Ok(()) => break folder,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(broken(error)),
            }
        };
        let mut profile = OsString::from("--user-data-dir=");
        profile.push(&folder);
        let mut args: Vec<OsString> = [
            "--headless",
            "--remote-debugging-pipe",
            "--no-first-run",
            "--no-startup-window",
            "--disable-extensions",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-sync",
            "--mute-audio",
            "--hide-scrollbars",
            // Nothing goes to the network or to this machine's ports, whatever a scene asks for: all
            // of it would go through a proxy that is not there.
            "--proxy-server=socks5://127.0.0.1:1",
            "--proxy-bypass-list=<-loopback>",
            "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
            // The same colours and the same edges of letters on every machine.
            "--force-color-profile=srgb",
            "--font-render-hinting=none",
            "--disable-lcd-text",
            "--autoplay-policy=no-user-gesture-required",
            // Calls between browsers would go past the proxy.
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
            // WebGL on a machine that has no graphics processor.
            "--enable-unsafe-swiftshader",
            // Containers often have little shared memory.
            "--disable-dev-shm-usage",
        ]
        .map(OsString::from)
        .to_vec();
        args.push(profile);
        let started = fonts(&folder).and_then(|set| launch(&browser.program, args, set));
        let (mut child, stdin, stdout) = match started {
            Ok(started) => started,
            Err(error) => {
                let _ = std::fs::remove_dir_all(&folder);
                return Err(RenderError::Browser(error.to_string()));
            }
        };
        let (send, heard) = channel();
        thread::spawn(move || {
            // Each message ends with a zero.
            for message in BufReader::new(stdout).split(0).map_while(Result::ok) {
                let Ok(message) = serde_json::from_slice(&message) else { continue };
                if send.send(message).is_err() {
                    break;
                }
            }
        });
        let (send, why) = channel();
        if let Some(stderr) = child.stderr.take() {
            thread::spawn(move || {
                // It says a lot here, such as `[7:7:1223/001734.57:FATAL:file.cc(1)] No sandbox.`
                for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                    let line = String::from_utf8_lossy(&line);
                    if let Some((_, fatal)) = line.split_once(":FATAL:")
                        && let Some((_, why)) = fatal.split_once("] ")
                    {
                        let _ = send.send(why.trim().chars().take(500).collect());
                    }
                }
            });
        }
        let timeout = browser.timeout;
        let (code, notes) = (HashMap::new(), Notes::default());
        Ok(Self {
            child,
            stdin,
            heard,
            why,
            session: None,
            timeout,
            next: 0,
            code,
            notes,
            drawn: false,
            films: Vec::new(),
            pieces: Vec::new(),
            folder,
        })
    }

    /// The browser is gone. Its last words may come a moment after that.
    fn stopped(&self) -> RenderError {
        RenderError::Browser(match self.why.recv_timeout(Duration::from_secs(1)) {
            Ok(why) => format!("it stopped. It said: {why}"),
            Err(_) => "it stopped".into(),
        })
    }

    /// Give the browser a command, and answer with its number.
    fn tell(&mut self, method: &str, params: Value) -> Result<u64, RenderError> {
        self.next += 1;
        let mut message = json!({ "id": self.next, "method": method, "params": params });
        if let Some(session) = &self.session {
            message["sessionId"] = json!(session);
        }
        let mut text = message.to_string().into_bytes();
        text.push(0);
        self.stdin.write_all(&text).map_err(|_| self.stopped())?;
        Ok(self.next)
    }

    /// Answer a request of the page: with the page itself or the scene, and with nothing else.
    fn serve(&mut self, request: &Value) -> Result<(), RenderError> {
        let address = request["request"]["url"].as_str().unwrap_or_default();
        let (kind, body) = if address == PAGE {
            ("text/html", "<!doctype html><body>")
        } else if let Some(code) = self.code.get(address) {
            ("text/javascript", code.as_str())
        } else {
            let no = json!({ "requestId": request["requestId"], "errorReason": "BlockedByClient" });
            return self.tell("Fetch.failRequest", no).map(drop);
        };
        let answer = json!({
            "requestId": request["requestId"], "responseCode": 200,
            "responseHeaders": [{ "name": "Content-Type", "value": format!("{kind}; charset=utf-8") }],
            "body": STANDARD.encode(body),
        });
        self.tell("Fetch.fulfillRequest", answer).map(drop)
    }

    /// Give the browser a command and wait for its answer.
    fn ask(&mut self, method: &str, params: Value) -> Result<Value, RenderError> {
        let id = self.tell(method, params)?;
        let until = Instant::now() + self.timeout;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let mut answer = self.heard.recv_timeout(left).map_err(|error| match error {
                RecvTimeoutError::Timeout => RenderError::TimedOut(self.timeout),
                RecvTimeoutError::Disconnected => self.stopped(),
            })?;
            if answer["id"] != id {
                match answer["method"].as_str() {
                    Some("Inspector.targetCrashed") => return Err(render::stopped()),
                    Some("Fetch.requestPaused") => self.serve(&answer["params"])?,
                    _ => {}
                }
                continue;
            }
            if let Some(why) = answer["error"]["message"].as_str() {
                return Err(RenderError::Browser(format!("{method}: {why}")));
            }
            return Ok(answer["result"].take());
        }
    }

    /// Run a script on the page and wait for what it promises.
    fn run(&mut self, code: String) -> Result<Value, RenderError> {
        let params = json!({ "expression": code, "awaitPromise": true, "returnByValue": true });
        let mut answer = self.ask("Runtime.evaluate", params)?;
        let thrown = &answer["exceptionDetails"];
        if !thrown.is_null() {
            // Only an error has a description. Anything else that is thrown is a value.
            let (it, more) = (&thrown["exception"], thrown["text"].as_str().unwrap_or_default());
            let why = it["description"].as_str().or(it["value"].as_str()).unwrap_or(more);
            return Err(RenderError::Scene(why.to_owned()));
        }
        let value = answer["result"]["value"].take();
        match value["thrown"].as_str() {
            Some(why) => Err(RenderError::Scene(why.to_owned())),
            None => Ok(value),
        }
    }

    /// Hand a file to the page, in parts that fit in a message.
    fn give(&mut self, name: &str, data: &[u8]) -> Result<(), RenderError> {
        for part in data.chunks(PART) {
            let part = STANDARD.encode(part);
            self.run(format!("__motion.give({}, \"{part}\")", json!(name)))?;
        }
        Ok(())
    }

    /// Hand over the pictures that the films show at a time.
    fn stills(&mut self, time: f64) -> Result<(), RenderError> {
        for (id, pieces) in self.pieces.clone() {
            let now = film::at(&pieces, time);
            let still = now.and_then(|(piece, at)| film::still(&self.films, &piece.src, at));
            let still = still.map(|picture| STANDARD.encode(picture));
            let src = now.map(|(piece, _)| &piece.src);
            self.run(format!("__motion.still({}, {}, {})", json!(id), json!(src), json!(still)))?;
        }
        Ok(())
    }

    /// The pixels of a frame, or none when the browser has lost its graphics.
    fn frame(
        &mut self,
        number: u32,
        fps: u32,
        size: (u32, u32),
    ) -> Result<Option<Vec<u8>>, RenderError> {
        let time = f64::from(number) / f64::from(fps);
        self.stills(time)?;
        let shown = self.run(format!("__motion.seek({})", json!(time)))?;
        let list = |name: &str| serde_json::from_value(shown[name].clone()).unwrap_or_default();
        let unused: Vec<String> = list("unused");
        // Nothing has been drawn before the first frame, so there is nothing to compare it with.
        match self.drawn {
            true => self.notes.unused.retain(|id| unused.contains(id)),
            false => self.notes.unused = unused,
        }
        self.drawn = true;
        for more in list("missing") {
            // One that a browser before this one said stays.
            if !self.notes.missing.contains(&more) {
                self.notes.missing.push(more);
            }
        }
        let picture = json!({ "format": "png", "optimizeForSpeed": true });
        let mut shot = self.ask("Page.captureScreenshot", picture)?;
        if shown["graphics"] == true && self.run("__motion.lost()".into())? == true {
            return Ok(None);
        }
        let png = shot["data"].take();
        let png = STANDARD.decode(png.as_str().unwrap_or_default()).map_err(broken)?;
        fit(Pixmap::decode_png(&png).map_err(broken)?, size).map(render::plain).map(Some)
    }
}

/// The browsers that Playwright has fetched, the newest first.
fn playwright() -> impl Iterator<Item = PathBuf> {
    let set = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let home = || match cfg!(windows) {
        true => set("LOCALAPPDATA"),
        false => set("HOME").map(|home| home.join(".cache")),
    };
    let folder = set("PLAYWRIGHT_BROWSERS_PATH").or_else(|| Some(home()?.join("ms-playwright")));
    let entries = folder.and_then(|folder| std::fs::read_dir(folder).ok()).into_iter().flatten();
    let mut found: Vec<(u32, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let number = entry.file_name().to_str()?.strip_prefix("chromium-")?.parse().ok()?;
            Some((number, entry.path()))
        })
        .collect();
    found.sort_by_key(|(number, _)| std::cmp::Reverse(*number));
    let inside = match cfg!(windows) {
        true => ["chrome-win64/chrome.exe", "chrome-win/chrome.exe"],
        false => ["chrome-linux64/chrome", "chrome-linux/chrome"],
    };
    found.into_iter().flat_map(move |(_, folder)| inside.map(|program| folder.join(program)))
}

/// Make a folder that only this user can open.
pub(crate) fn private(folder: &Path) -> std::io::Result<()> {
    // On Windows the folder for temporary files is the user's own already.
    #[cfg_attr(windows, expect(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

/// What tells the browser how to draw letters. A Linux machine has settings for that, which Chromium
/// follows, and most of them move the edges of letters to whole pixels. The machine's fonts stay.
fn fonts(folder: &Path) -> std::io::Result<Option<(&'static str, PathBuf)>> {
    const NAME: &str = "FONTCONFIG_FILE";
    // Where fontconfig looks. If the settings are nowhere there, it knows better than we do.
    let set = |name: &str| std::env::var_os(name).filter(|it| !it.is_empty()).map(PathBuf::from);
    let folders = [set("FONTCONFIG_PATH"), Some("/etc/fonts".into())];
    let known = folders.into_iter().flatten().map(|folder| folder.join("fonts.conf"));
    // The browser starts in another folder.
    let known = known.filter_map(|file| std::path::absolute(file).ok());
    let own = set(NAME).or_else(|| known.into_iter().find(|file| file.is_file()));
    let Some(own) = own.as_deref().and_then(Path::to_str).filter(|_| !cfg!(windows)) else {
        return Ok(None);
    };
    let own = own.replace('&', "&amp;").replace('<', "&lt;");
    let set = ["pattern", "font"].map(|target| {
        format!(
            "<match target=\"{target}\">\
             <edit name=\"antialias\" mode=\"assign\"><bool>true</bool></edit>\
             <edit name=\"hinting\" mode=\"assign\"><bool>false</bool></edit>\
             <edit name=\"autohint\" mode=\"assign\"><bool>false</bool></edit>\
             <edit name=\"hintstyle\" mode=\"assign\"><const>hintnone</const></edit>\
             <edit name=\"rgba\" mode=\"assign\"><const>none</const></edit></match>"
        )
    });
    let file = folder.join("fonts.conf");
    let text = format!(
        "<?xml version=\"1.0\"?><!DOCTYPE fontconfig SYSTEM \"fonts.dtd\"><fontconfig>\
         <include ignore_missing=\"yes\">{own}</include>{}</fontconfig>",
        set.concat()
    );
    std::fs::write(&file, text)?;
    Ok(Some((NAME, file)))
}

/// Start the browser. Also answers with where to write to it, and where to read what it says.
#[cfg(unix)]
fn launch(
    program: &Path,
    args: Vec<OsString>,
    set: Option<(&str, PathBuf)>,
) -> std::io::Result<(Child, PipeWriter, PipeReader)> {
    let ((its_in, to), (from, its_out)) = (pipe()?, pipe()?);
    let mut command = Command::new("/bin/sh");
    command.args(["-c", START]).arg(program).args(args).envs(set);
    // Chromium does not start its own sandbox for the root user, as in most containers.
    if rustix::process::geteuid().is_root() {
        command.arg("--no-sandbox");
    }
    command.current_dir("/").stdin(its_in).stdout(its_out).stderr(Stdio::piped());
    Ok((command.spawn()?, to, from))
}

/// Start the browser. Also answers with where to write to it, and where to read what it says.
///
/// Windows has no third and fourth file. The browser is told the numbers of its ends of the pipes.
#[cfg(windows)]
fn launch(
    program: &Path,
    args: Vec<OsString>,
    set: Option<(&str, PathBuf)>,
) -> std::io::Result<(Child, PipeWriter, PipeReader)> {
    use std::{
        os::windows::io::{AsRawHandle, RawHandle},
        sync::{Mutex, PoisonError},
    };
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};

    // Whatever starts while a pipe can be inherited gets it, and would keep it open.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let ((its_in, to), (from, its_out)) = (pipe()?, pipe()?);
    let share = |handle: RawHandle| {
        // SAFETY: the handle is open, because `its_in` and `its_out` live to the end of this function.
        match unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } {
            0 => Err(std::io::Error::last_os_error()),
            _ => Ok(handle as usize),
        }
    };
    let (reads, writes) = (share(its_in.as_raw_handle())?, share(its_out.as_raw_handle())?);
    let mut command = Command::new(program);
    command
        .args(args)
        .envs(set)
        .arg(format!("--remote-debugging-io-pipes={reads},{writes}"))
        // An administrator's browser would start itself again without those rights, and without us.
        .arg("--do-not-de-elevate");
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    Ok((command.spawn()?, to, from))
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Its other processes end a moment after it, and may still write.
        for _ in 0..80 {
            if std::fs::remove_dir_all(&self.folder).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
}

/// A picture of exactly this size. The browser rounds the sides of a frame in its own way, so there
/// can be a row or a column too many or too few, which then repeats the last.
fn fit(picture: Pixmap, (width, height): (u32, u32)) -> Result<Pixmap, RenderError> {
    if (picture.width(), picture.height()) == (width, height) {
        return Ok(picture);
    }
    let near = |a: u32, b: u32| a.abs_diff(b) <= 2;
    let fitted = Pixmap::new(width, height)
        .filter(|_| near(picture.width(), width) && near(picture.height(), height));
    let mut fitted = fitted.ok_or_else(|| {
        broken(format!("the browser drew {} by {}", picture.width(), picture.height()))
    })?;
    for (at, pixel) in fitted.pixels_mut().iter_mut().enumerate() {
        let (x, y) = (at as u32 % width, at as u32 / width);
        let from = picture.pixel(x.min(picture.width() - 1), y.min(picture.height() - 1));
        *pixel = from.unwrap_or(*pixel);
    }
    Ok(fitted)
}

fn broken(error: impl std::fmt::Display) -> RenderError {
    RenderError::Renderer(error.to_string())
}
