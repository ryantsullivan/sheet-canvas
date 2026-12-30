//! Engines as real processes, for what one process cannot show: signals, and two sessions in one
//! project. Each test starts this same test binary again with `CHILD_KIND` set, which runs only
//! `child_engine`, an engine speaking MCP on its stdin and stdout.

mod support;

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// Not a test of its own: the body of every child process. It does nothing in a normal run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn child_engine() {
    let (Ok(kind), Ok(root)) = (std::env::var("CHILD_KIND"), std::env::var("CHILD_ROOT")) else {
        return;
    };
    let kind: &'static str = kind.leak();
    let root = Path::new(&root);
    let engine = match std::env::var("CHILD_PAGELESS") {
        Ok(_) => support::pageless_engine(root, &[kind]),
        Err(_) => support::engine(root, &[kind]),
    };
    canvas_engine::run(engine).await.unwrap();
}

struct Session {
    child: Child,
    /// Gone once the session is stopped by closing it.
    stdin: Option<ChildStdin>,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Session {
    fn start(root: &Path, kind: &str) -> Self {
        Self::spawn(Command::new(std::env::current_exe().unwrap()), root, kind)
    }

    fn spawn(mut command: Command, root: &Path, kind: &str) -> Self {
        let mut child = command
            .args(["--exact", "child_engine", "--nocapture"])
            .env("CHILD_KIND", kind)
            .env("CHILD_ROOT", root)
            .env("CANVAS_ALLOWED_HOSTS", "box.example")
            .env("XDG_STATE_HOME", root.join("state"))
            .env("LOCALAPPDATA", root.join("state"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Self { child, stdin, lines }
    }

    /// Call a tool and return its structured content.
    async fn call(&mut self, name: &str, args: Value) -> Value {
        let message = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}});
        self.stdin.as_mut().unwrap().write_all(format!("{message}\n").as_bytes()).await.unwrap();
        let reply = async {
            // The test harness prints lines of its own, sometimes without ending them.
            while let Some(line) = self.lines.next_line().await.unwrap() {
                if let Some(at) = line.find("{\"") {
                    let reply: Value = serde_json::from_str(&line[at..]).unwrap();
                    return reply["result"]["structuredContent"].clone();
                }
            }
            panic!("the engine stopped before it answered");
        };
        tokio::time::timeout(Duration::from_secs(15), reply).await.expect("no answer")
    }

    /// Stop the engine the way Claude Code does on this system, and wait until it is gone.
    async fn stop(&mut self) {
        #[cfg(unix)]
        self.signal("TERM");
        #[cfg(windows)]
        drop(self.stdin.take());
        let stopped = tokio::time::timeout(Duration::from_secs(10), self.child.wait()).await;
        assert!(stopped.expect("the engine did not stop").unwrap().success());
    }

    #[cfg(unix)]
    fn signal(&self, name: &str) {
        let pid = self.child.id().unwrap().to_string();
        let sent = std::process::Command::new("kill").args([&format!("-{name}"), &pid]).status();
        assert!(sent.unwrap().success());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_stop_signal_saves_the_last_edits() {
    let stop = |signal: &'static str| async move {
        let root = support::temp_dir("signal");
        std::fs::write(root.join("a.note"), "one").unwrap();
        let mut session = Session::start(&root, "note");
        session.call("note_append", json!({"path":"a.note","text":" two"})).await;
        let link = std::fs::read_to_string(root.join(".running")).unwrap();
        assert!(link.contains("/k/note/?token="), "{link}");
        session.signal(signal);
        // Stdin stays open, as it does when only the engine is told to stop.
        let status = tokio::time::timeout(Duration::from_secs(10), session.child.wait())
            .await
            .unwrap_or_else(|_| panic!("the engine did not stop on {signal}"))
            .unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a.note")).unwrap(), "one two", "{signal}");
        assert!(!root.join(".running").exists(), "{signal}: the module was not told to stop");
        assert!(status.success(), "{signal}: {status}");
        assert!(!root.join(".canvas-engine/hub.json").exists(), "{signal}: the hub role is freed");
        let locks = canvas_engine::lock::LockFile::list(&root.join(".test-canvas"));
        assert!(locks.is_empty(), "{signal}: the lock file is removed");
    };
    tokio::join!(stop("TERM"), stop("INT"), stop("HUP"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_signal_ignored_from_the_start_stays_ignored() {
    let root = support::temp_dir("nohup");
    let mut command = Command::new("sh");
    command.args(["-c", "trap '' HUP; exec \"$0\" \"$@\""]).arg(std::env::current_exe().unwrap());
    let mut session = Session::spawn(command, &root, "note");
    session.call("note_append", json!({"path":"a.note","text":"one"})).await;
    session.signal("HUP");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let reply = session.call("note_append", json!({"path":"a.note","text":" two"})).await;
    assert_eq!(reply["text"], "one two");
}

#[cfg(unix)]
#[tokio::test]
async fn a_signal_stops_an_engine_that_is_still_starting() {
    // A hub that takes connections and never answers holds up the start.
    let silent = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let root = support::temp_dir("starting");
    let info = canvas_engine::hub::HubInfo {
        engine_version: canvas_engine::hub::ENGINE_VERSION.to_string(),
        embed_contract: canvas_engine::hub::EMBED_CONTRACT,
        pid: std::process::id(),
        started: None,
        port: silent.local_addr().unwrap().port(),
        token: "t".into(),
        secret: "s".into(),
    };
    canvas_engine::hub::write_hub(&root, &info).unwrap();
    let mut session = Session::start(&root, "note");
    let asked = tokio::time::timeout(Duration::from_secs(10), silent.accept()).await;
    let _connection = asked.expect("the engine asks the hub first").unwrap();
    session.signal("TERM");
    let status = tokio::time::timeout(Duration::from_secs(2), session.child.wait()).await;
    assert!(status.expect("the engine did not stop").unwrap().success());
}

fn pageless(root: &Path, kind: &str) -> Session {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.env("CHILD_PAGELESS", "1");
    Session::spawn(command, root, kind)
}

/// Open the page a session links to, and return its port and status.
async fn open_page(session: &mut Session, kind: &str) -> (u16, u16) {
    let reply = session.call(&format!("{kind}_read"), json!({"path":format!("a.{kind}")})).await;
    let link = reply["link"].as_str().unwrap().to_string();
    let (port, path) = link.strip_prefix("http://127.0.0.1:").unwrap().split_once('/').unwrap();
    let port = port.parse().unwrap();
    (port, support::get(port, &format!("/{path}"), &[]).await.0)
}

/// Ctrl+Break is what Windows can send to one process group, as closing its window reaches all of them.
#[cfg(windows)]
#[tokio::test]
async fn ctrl_break_saves_the_last_edits() {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent};
    let root = support::temp_dir("ctrl-break");
    std::fs::write(root.join("a.note"), "one").unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
    command.creation_flags(CREATE_NEW_PROCESS_GROUP);
    let mut session = Session::spawn(command, &root, "note");
    session.call("note_append", json!({"path":"a.note","text":" two"})).await;
    // SAFETY: the call takes no pointers.
    let sent = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, session.child.id().unwrap()) };
    assert_ne!(sent, 0, "{}", std::io::Error::last_os_error());
    let status = tokio::time::timeout(Duration::from_secs(10), session.child.wait()).await;
    assert!(status.expect("the engine did not stop").unwrap().success());
    assert_eq!(std::fs::read_to_string(root.join("a.note")).unwrap(), "one two");
    assert!(!root.join(".canvas-engine/hub.json").exists(), "the hub role is freed");
}

#[tokio::test]
async fn closing_the_session_saves_the_last_edits() {
    let root = support::temp_dir("closing");
    let mut session = Session::start(&root, "note");
    session.call("note_append", json!({"path":"a.note","text":"one"})).await;
    drop(session.stdin.take());
    let status = tokio::time::timeout(Duration::from_secs(10), session.child.wait()).await;
    assert!(status.expect("the engine did not stop").unwrap().success());
    assert_eq!(std::fs::read_to_string(root.join("a.note")).unwrap(), "one");
}

/// Wait until a spoke whose hub stopped has claimed the role, and its links lead to the new hub, which
/// comes a moment later: `done` is given each link.
async fn becomes_the_hub(
    session: &mut Session,
    root: &Path,
    kind: &str,
    done: impl Fn(&str) -> bool,
) {
    eventually("the spoke becomes the hub", || canvas_engine::hub::read_hub(root).is_some()).await;
    for _ in 0..50 {
        let reply =
            session.call(&format!("{kind}_read"), json!({"path":format!("a.{kind}")})).await;
        if done(reply["link"].as_str().unwrap()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the links still lead to the old hub");
}

/// Wait for a condition; a spoke checks its hub every three seconds.
async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..100 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what}");
}

#[tokio::test]
async fn a_second_session_of_the_same_canvas_gets_its_own_page() {
    let root = support::temp_dir("second");
    let mut first = Session::start(&root, "note");
    let (first_port, status) = open_page(&mut first, "note").await;
    assert_eq!(status, 200);
    let mut second = Session::start(&root, "note");
    let (second_port, status) = open_page(&mut second, "note").await;
    assert_eq!(status, 200);
    assert_ne!(first_port, second_port);

    // Both edit the same file, through the disk.
    first.call("note_append", json!({"path":"a.note","text":"shared"})).await;
    let mut text = Value::Null;
    for _ in 0..50 {
        text = second.call("note_read", json!({"path":"a.note"})).await["text"].clone();
        if text == "shared" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(text, "shared");
}

#[tokio::test]
async fn a_spoke_keeps_its_kind_until_it_stops() {
    let root = support::temp_dir("spokes");
    let hub = support::engine(&root, &["deck"]);
    canvas_engine::hub::start(&hub).await.unwrap();
    let hub_port = hub.addr().unwrap().port();
    let mut first = Session::start(&root, "sheet");
    assert_eq!(open_page(&mut first, "sheet").await, (hub_port, 200));
    let spoke_port = hub.spokes.get("sheet").unwrap().port;

    // A second session of the same canvas does not take the kind over.
    let mut second = Session::start(&root, "sheet");
    let (second_port, status) = open_page(&mut second, "sheet").await;
    assert_eq!(status, 200);
    assert_ne!(second_port, hub_port);
    assert_eq!(hub.spokes.get("sheet").unwrap().port, spoke_port);

    // A hub that lost a spoke gets it back.
    hub.spokes.remove_port(spoke_port);
    eventually("the spoke registers again", || {
        hub.spokes.get("sheet").is_some_and(|s| s.port == spoke_port)
    })
    .await;

    // After the first one stops, a new session takes its place, though the hub was not told. The second
    // one would too, whichever asks first.
    second.child.kill().await.unwrap();
    first.child.kill().await.unwrap();
    let mut third = Session::start(&root, "sheet");
    assert_eq!(open_page(&mut third, "sheet").await, (hub_port, 200));
    assert_ne!(hub.spokes.get("sheet").unwrap().port, spoke_port);
}

#[tokio::test]
async fn an_engine_without_a_page_joins_a_hub_and_never_becomes_one() {
    let root = support::temp_dir("pageless");
    let mut sheet = pageless(&root, "sheet");
    sheet.call("sheet_read", json!({"path":"a.sheet"})).await;
    assert!(canvas_engine::hub::read_hub(&root).is_none(), "it has no page to share");

    // A canvas with a page starts later: it becomes the hub, and the first one joins it.
    let mut deck = Session::start(&root, "deck");
    let (deck_port, status) = open_page(&mut deck, "deck").await;
    assert_eq!(status, 200);
    let mut page = (0, 0);
    for _ in 0..100 {
        page = open_page(&mut sheet, "sheet").await;
        if page.0 == deck_port {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(page, (deck_port, 200));

    // It does not take the hub's place either, and its links stop naming the stopped hub.
    deck.stop().await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(canvas_engine::hub::read_hub(&root).is_none());
    assert_ne!(open_page(&mut sheet, "sheet").await.0, deck_port);
}

#[tokio::test]
async fn a_spoke_takes_over_when_another_project_has_the_old_port() {
    let root = support::temp_dir("takeover");
    let mut deck = Session::start(&root, "deck");
    let (deck_port, _) = open_page(&mut deck, "deck").await;
    let mut sheet = Session::start(&root, "sheet");
    assert_eq!(open_page(&mut sheet, "sheet").await, (deck_port, 200));

    deck.stop().await;
    // Another project's hub starts on the port that is free again.
    let mut other = support::engine(&support::temp_dir("other"), &["deck"]);
    std::sync::Arc::get_mut(&mut other).unwrap().config.default_port = deck_port;
    canvas_engine::hub::start(&other).await.unwrap();
    assert_eq!(other.addr().unwrap().port(), deck_port);

    let old = format!("http://127.0.0.1:{deck_port}/");
    becomes_the_hub(&mut sheet, &root, "sheet", |link| !link.starts_with(&old)).await;
    let (port, status) = open_page(&mut sheet, "sheet").await;
    assert_ne!(port, deck_port);
    assert_eq!(status, 200);
    // It has no hub to ask for the stopped canvas's blocks, and does not ask itself.
    let link = sheet.call("sheet_read", json!({"path":"a.sheet"})).await["link"].clone();
    let token = link.as_str().unwrap().split_once("token=").unwrap().1.to_string();
    let block = format!("/api/embed?kind=deck&src=a.deck&token={token}");
    let answer = tokio::time::timeout(Duration::from_secs(5), support::get(port, &block, &[]));
    assert!(answer.await.unwrap().1.contains("Install the deck canvas"));
}

#[tokio::test]
async fn a_second_session_becomes_the_hub_when_the_first_stops() {
    let root = support::temp_dir("inherit");
    let mut first = Session::start(&root, "note");
    let (first_port, _) = open_page(&mut first, "note").await;
    let mut second = Session::start(&root, "note");
    let (second_port, _) = open_page(&mut second, "note").await;
    let own_link = second.call("note_read", json!({"path":"a.note"})).await["link"].clone();
    let own_token = own_link.as_str().unwrap().split_once("token=").unwrap().1.to_string();
    let second_cookie = format!("canvas_token_{second_port}={own_token}");
    let first_link = first.call("note_read", json!({"path":"a.note"})).await["link"].clone();

    first.stop().await;
    becomes_the_hub(&mut second, &root, "note", |link| first_link == link).await;
    // Pages opened in either session keep working, also behind a forwarded host without a port.
    let second_token = second.call("note_read", json!({"path":"a.note"})).await["link"].clone();
    assert_eq!(first_link, second_token, "the first session's link opens the new hub");
    assert_eq!(open_page(&mut second, "note").await, (first_port, 200));
    let cookie = [("Cookie", second_cookie.as_str()), ("Host", "box.example")];
    assert_eq!(support::get(second_port, "/", &cookie).await.0, 200);
}

#[tokio::test]
async fn a_slow_spoke_keeps_its_kind() {
    let root = support::temp_dir("slow-spoke");
    let hub = support::engine(&root, &["deck"]);
    canvas_engine::hub::start(&hub).await.unwrap();
    // It takes connections and never answers.
    let silent = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = silent.local_addr().unwrap().port();
    hub.spokes.register(canvas_engine::hub::Spoke {
        kinds: vec!["sheet".into()],
        pid: std::process::id(),
        started: None,
        port,
        token: "t".into(),
        engine_version: canvas_engine::hub::ENGINE_VERSION.into(),
        embed_contract: canvas_engine::hub::EMBED_CONTRACT,
        files: Vec::new(),
    });
    let mut second = Session::start(&root, "sheet");
    assert_eq!(open_page(&mut second, "sheet").await.1, 200);
    assert_eq!(hub.spokes.get("sheet").unwrap().port, port);

    // When its process has gone, whatever has its port now is not taken for it.
    let mut gone = hub.spokes.get("sheet").unwrap();
    gone.pid = u32::MAX - 1;
    hub.spokes.register(gone);
    assert!(hub.spokes.get("sheet").is_none());
    eventually("the second session joins", || hub.spokes.get("sheet").is_some()).await;
    assert_ne!(hub.spokes.get("sheet").unwrap().port, port);
}

#[tokio::test]
async fn two_sessions_editing_at_once_keep_both_edits() {
    let round = |gap: u64| async move {
        let root = support::temp_dir("both");
        std::fs::write(root.join("a.note"), "base").unwrap();
        let mut first = Session::start(&root, "note");
        first.call("note_read", json!({"path":"a.note"})).await;
        let mut second = Session::start(&root, "note");
        second.call("note_read", json!({"path":"a.note"})).await;
        first.call("note_append", json!({"path":"a.note","text":" A"})).await;
        tokio::time::sleep(Duration::from_millis(gap)).await;
        second.call("note_append", json!({"path":"a.note","text":" B"})).await;
        // A busy computer takes longer than a second and a half to save. An edit that is lost never comes.
        let saved = || std::fs::read_to_string(root.join("a.note")).unwrap();
        for _ in 0..100 {
            if ["base A B", "base B A"].contains(&saved().as_str()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        // And both sessions have read what the other wrote.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let text = saved();
        assert!(["base A B", "base B A"].contains(&text.as_str()), "{gap} ms apart: {text}");
        for session in [&mut first, &mut second] {
            let live = session.call("note_read", json!({"path":"a.note"})).await;
            assert_eq!(live["text"], text.as_str(), "{gap} ms apart");
        }
    };
    tokio::join!(round(0), round(5), round(50), round(150), round(300));
}

#[tokio::test]
async fn the_next_session_serves_the_page_that_was_open() {
    let root = support::temp_dir("again");
    let mut first = Session::start(&root, "note");
    let read = |s: Value| s["link"].as_str().unwrap().to_string();
    let link = read(first.call("note_read", json!({"path":"a.note"})).await);

    // Stopped in an orderly way, then as a crash would.
    for orderly in [true, false] {
        match orderly {
            true => first.stop().await,
            false => first.child.kill().await.unwrap(),
        }
        first = Session::start(&root, "note");
        assert_eq!(read(first.call("note_read", json!({"path":"a.note"})).await), link);
        assert_eq!(open_page(&mut first, "note").await.1, 200);
    }

    // Two canvases that start together share it, each with its own page.
    first.stop().await;
    let (mut note, mut deck) = (Session::start(&root, "note"), Session::start(&root, "deck"));
    let links = tokio::join!(
        note.call("note_read", json!({"path":"a.note"})),
        deck.call("deck_read", json!({"path":"a.deck"}))
    );
    let page = |link: String| link.split('&').next().unwrap().to_string();
    assert_eq!(page(read(links.0)), page(link.clone()));
    assert_eq!(page(read(links.1)), page(link.replace("/k/note/", "/k/deck/")));

    // When something else has the port, the page moves, with a new token the other never heard.
    let port: u16 = link.split(['/', ':']).nth(4).unwrap().parse().unwrap();
    for mut session in [note, deck] {
        session.child.kill().await.unwrap();
    }
    let taken = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    let mut other = Session::start(&root, "note");
    let elsewhere = read(other.call("note_read", json!({"path":"a.note"})).await);
    let token = |link: &str| page(link.to_string()).split_once("token=").unwrap().1.to_string();
    assert_ne!(token(&elsewhere), token(&link));
    assert_eq!(open_page(&mut other, "note").await.1, 200);
    drop(taken);
    other.stop().await;
    let mut back = Session::start(&root, "note");
    assert_eq!(read(back.call("note_read", json!({"path":"a.note"})).await), elsewhere);
}

/// Everything the home page on this port shows.
async fn home(port: u16, token: &str) -> Value {
    let (status, body) = support::ask(port, token, "GET", "/api/home/files", json!(null)).await;
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}

/// The port and key of the pages that a session's links lead to.
async fn page_of(session: &mut Session, kind: &str) -> (u16, String) {
    let read = json!({"path": format!("a.{kind}")});
    let link = session.call(&format!("{kind}_read"), read).await["link"].clone();
    let (address, token) = link.as_str().unwrap().split_once("/?token=").unwrap();
    let port = address.split('/').nth(2).unwrap().rsplit(':').next().unwrap();
    (port.parse().unwrap(), token.to_string())
}

#[tokio::test]
async fn the_home_page_goes_on_when_the_hub_stops_and_brings_back_what_it_deleted() {
    let root = support::temp_dir("home-goes-on");
    std::fs::write(root.join("a.deck"), "Slides").unwrap();
    std::fs::write(root.join("a.sheet"), "Numbers").unwrap();
    let mut deck = Session::start(&root, "deck");
    let (port, token) = page_of(&mut deck, "deck").await;
    let mut sheet = Session::start(&root, "sheet");
    assert_eq!(page_of(&mut sheet, "sheet").await, (port, token.clone()));
    let delete = json!({"path": "a.deck"});
    let gone = support::ask(port, &token, "POST", "/api/deck/home/delete", delete).await;
    let id: Value = serde_json::from_str(&gone.1).unwrap();

    // The other engine takes over the address with its key, so a page left open goes on.
    let old = deck.call("deck_read", json!({"path": "b.deck"})).await["link"].clone();
    deck.stop().await;
    let at = old.as_str().unwrap().split_once("/k/").unwrap().0.to_string();
    becomes_the_hub(&mut sheet, &root, "sheet", |link| link.starts_with(&at)).await;
    let list = home(port, &token).await;
    let titles: Vec<_> = list["files"].as_array().unwrap().iter().map(|f| &f["title"]).collect();
    assert_eq!(titles, ["Numbers"]);
    assert_eq!(list["deleted"][0]["title"], "Slides");

    // The canvas of the deleted file has stopped, and it comes back all the same.
    let (status, back) =
        support::ask(port, &token, "POST", "/api/home/restore", json!({"id": id["id"]})).await;
    assert_eq!((status, back.contains("\"a.deck\"")), (200, true), "{back}");
    assert_eq!(std::fs::read_to_string(root.join("a.deck")).unwrap(), "Slides");
}

#[tokio::test]
async fn all_files_of_a_second_session_leads_to_the_first_ones_home_page() {
    let root = support::temp_dir("home-second");
    std::fs::write(root.join("a.note"), "One").unwrap();
    let mut first = Session::start(&root, "note");
    let (port, token) = page_of(&mut first, "note").await;
    let mut second = Session::start(&root, "note");
    let (own_port, own_token) = page_of(&mut second, "note").await;
    assert_ne!(port, own_port);
    let place = support::ask(own_port, &own_token, "GET", "/api/home/where", json!(null)).await;
    let place: Value = serde_json::from_str(&place.1).unwrap();
    assert_eq!(place["href"], format!("http://127.0.0.1:{port}/k/home/?token={token}"));
    assert_eq!(home(port, &token).await["files"][0]["title"], "One");

    // Once the first has stopped, it has the home page itself.
    first.stop().await;
    let at = format!("http://127.0.0.1:{port}/");
    becomes_the_hub(&mut second, &root, "note", |link| link.starts_with(&at)).await;
    let place = support::ask(port, &token, "GET", "/api/home/where", json!(null)).await;
    assert_eq!(place.1, "{\"href\":\"/k/home/\"}");
}

#[tokio::test]
async fn a_page_of_a_killed_session_does_not_keep_its_file_from_being_deleted() {
    let root = support::temp_dir("home-killed");
    let shown = root.join(".canvas-engine/locks/shown");
    std::fs::create_dir_all(&shown).unwrap();
    std::fs::write(root.join("a.note"), "One").unwrap();
    // Its lock ended with it, and the file of the lock is still there.
    std::fs::write(shown.join("0123.lock"), "note:a.note").unwrap();
    let mut session = Session::start(&root, "note");
    let (port, token) = page_of(&mut session, "note").await;
    let delete = json!({"path": "a.note"});
    let gone = support::ask(port, &token, "POST", "/api/note/home/delete", delete).await;
    assert_eq!(gone.0, 200, "{}", gone.1);
}

#[tokio::test]
async fn claude_gets_every_kind_from_any_canvas_and_any_session() {
    let root = support::temp_dir("everything");
    std::fs::write(root.join("a.note"), "One").unwrap();
    std::fs::write(root.join("b.memo"), "Two").unwrap();
    let mut hub = Session::start(&root, "note");
    let port = |text: &str| {
        text.split("127.0.0.1:").nth(1).unwrap().split('/').next().unwrap().to_string()
    };
    let first = hub.call("note_read", json!({ "path": "a.note" })).await;
    let mut spoke = Session::start(&root, "memo");
    // It is known to the hub from here on.
    spoke.call("memo_read", json!({ "path": "b.memo" })).await;
    let mut second = Session::start(&root, "note");
    let everything = json!({ "everything": true });
    let mut told = Vec::new();
    for (session, tool) in
        [(&mut hub, "note_read"), (&mut spoke, "memo_read"), (&mut second, "note_read")]
    {
        told.push(
            session.call(tool, everything.clone()).await["text"].as_str().unwrap().to_string(),
        );
    }
    assert!(
        told[0].contains("- note · a.note · \"One\" · 1 word · http://127.0.0.1:"),
        "{}",
        told[0]
    );
    assert!(told[0].contains("&doc=memo:b.memo"), "{}", told[0]);
    assert_eq!(port(&told[0]), port(first["link"].as_str().unwrap()));
    assert_eq!((&told[1], &told[2]), (&told[0], &told[0]));
}
