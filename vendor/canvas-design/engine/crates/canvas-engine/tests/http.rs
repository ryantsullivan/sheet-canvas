mod support;

use std::sync::Arc;
use std::time::Duration;

use canvas_engine::yrs::sync::{Awareness, Message, SyncMessage};
use canvas_engine::yrs::updates::decoder::Decode;
use canvas_engine::yrs::updates::encoder::Encode;
use canvas_engine::yrs::{Doc, GetString, Map, ReadTxn, StateVector, Text, Transact, Update};
use futures_util::{SinkExt, StreamExt};
use support::get;

async fn start(engine: &Arc<canvas_engine::Engine>) -> u16 {
    canvas_engine::hub::start(engine).await.unwrap();
    engine.addr().unwrap().port()
}

#[tokio::test]
async fn page_needs_token_and_allowed_host() {
    let root = support::temp_dir("guard");
    let web = root.join("web");
    std::fs::create_dir_all(&web).unwrap();
    std::fs::write(web.join("index.html"), "<p>canvas</p>").unwrap();
    let engine = {
        let mut config = canvas_engine::EngineConfig::from_env("guard-canvas", "0", "0", 0);
        config.root = root.clone();
        config.web_dir = Some(web);
        let m: Arc<dyn canvas_engine::Module> =
            Arc::new(support::Notes { kind: "note", root: root.clone() });
        canvas_engine::Engine::new(config, vec![m], canvas_engine::Fonts::new()).unwrap()
    };
    let port = start(&engine).await;
    let token = engine.token().to_string();

    assert_eq!(get(port, "/healthz", &[]).await.0, 200);
    assert_eq!(get(port, "/", &[]).await.0, 401);
    let (status, no_key) = get(port, "/", &[("Accept", "text/html,*/*;q=0.8")]).await;
    assert_eq!(status, 401);
    assert!(no_key.contains("<html") && no_key.contains("This link has no key"), "{no_key}");
    assert!(!no_key.contains(&token) && !no_key.contains("Set-Cookie"), "{no_key}");
    // It leads to the same file again, without the key that did not fit.
    let old = "/k/note/?token=stale&doc=a.note";
    let (_, old) = get(port, old, &[("Accept", "text/html")]).await;
    assert!(old.contains("<a href=\"/k/note/?doc=a.note\">Try again</a>"), "{old}");
    assert!(old.contains("Say in Claude Code") && !old.contains("stale"), "{old}");
    let (status, body) = get(port, &format!("/?token={token}"), &[]).await;
    assert_eq!(status, 200);
    assert!(body.contains("<p>canvas</p>"));
    assert!(body.contains("HttpOnly"));
    // Frames only from the module's own origins, and from none that would add to the policy.
    assert!(body.contains("; frame-src 'self' http://127.0.0.1:4500\r\n"), "{body}");
    assert_eq!(get(port, "/", &[("Cookie", &format!("canvas_token_{port}={token}"))]).await.0, 200);
    assert_eq!(get(port, &format!("/?token={token}"), &[("Host", "evil.example")]).await.0, 403);
    assert_eq!(get(port, "/", &[("Cookie", &format!("canvas_token_{port}=wrong"))]).await.0, 401);
    assert_eq!(
        get(port, &format!("/../../etc/passwd?token={token}"), &[]).await.0,
        404,
        "nothing but the page's own files"
    );
    // A stale link never replaces a good cookie.
    let (status, body) =
        get(port, "/?token=stale", &[("Cookie", &format!("canvas_token_{port}={token}"))]).await;
    assert_eq!(status, 200);
    assert!(!body.contains("Set-Cookie") && !body.contains("set-cookie"));
    // A WebSocket for a file outside the project, or one no canvas owns, is refused.
    for doc in ["note:../../etc/passwd", "note:notes.txt"] {
        let url = format!("ws://127.0.0.1:{port}/ws?doc={doc}");
        let mut request =
            tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(url)
                .unwrap();
        request.headers_mut().insert("x-canvas-token", token.parse().unwrap());
        request.headers_mut().insert("origin", format!("http://127.0.0.1:{port}").parse().unwrap());
        match tokio_tungstenite::connect_async(request).await {
            Err(tokio_tungstenite::tungstenite::Error::Http(r)) => {
                assert_eq!(r.status().as_u16(), 404, "{doc}")
            }
            other => panic!("{doc} should be refused, got {:?}", other.map(|_| ())),
        }
    }
}

#[tokio::test]
async fn websocket_syncs_a_live_document() {
    let root = support::temp_dir("ws");
    std::fs::write(root.join("d.note"), "abc").unwrap();
    let engine = support::engine(&root, &["note"]);
    let port = start(&engine).await;
    let url = format!("ws://127.0.0.1:{port}/ws?doc=note:d.note");
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(url)
            .unwrap();
    request.headers_mut().insert("x-canvas-token", engine.token().parse().unwrap());
    request.headers_mut().insert("origin", format!("http://127.0.0.1:{port}").parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();

    // Our replica asks for everything.
    let local = Doc::new();
    let step1 = Message::Sync(SyncMessage::SyncStep1(StateVector::default())).encode_v1();
    socket.send(tokio_tungstenite::tungstenite::Message::Binary(step1.into())).await.unwrap();
    let apply = |data: &[u8]| {
        let mut decoder = canvas_engine::yrs::updates::decoder::DecoderV1::new(
            canvas_engine::yrs::encoding::read::Cursor::new(data),
        );
        let mut reader = canvas_engine::yrs::sync::MessageReader::new(&mut decoder);
        while let Some(Ok(m)) = reader.next() {
            if let Message::Sync(SyncMessage::SyncStep2(u) | SyncMessage::Update(u)) = m {
                local.transact_mut().apply_update(Update::decode_v1(&u).unwrap()).unwrap();
            }
        }
    };
    for _ in 0..4 {
        if let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_secs(2), socket.next()).await
        {
            apply(&msg.into_data());
        }
        if local.get_or_insert_text("body").get_string(&local.transact()) == "abc" {
            break;
        }
    }
    assert_eq!(local.get_or_insert_text("body").get_string(&local.transact()), "abc");

    // A change from the page reaches the engine's document.
    let before = local.transact().state_vector();
    local.get_or_insert_text("body").insert(&mut local.transact_mut(), 3, "!");
    let update = local.transact().encode_state_as_update_v1(&before);
    let msg = Message::Sync(SyncMessage::Update(update)).encode_v1();
    socket.send(tokio_tungstenite::tungstenite::Message::Binary(msg.into())).await.unwrap();
    let live = engine.docs.open("note:d.note").await.unwrap();
    let mut text = String::new();
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        text = live.doc().get_or_insert_text("body").get_string(&live.doc().transact());
        if text == "abc!" {
            break;
        }
    }
    assert_eq!(text, "abc!");
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn page(engine: &canvas_engine::Engine, port: u16, doc: &str) -> Socket {
    let url = format!("ws://127.0.0.1:{port}/ws?doc={doc}");
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(url)
            .unwrap();
    request.headers_mut().insert("x-canvas-token", engine.token().parse().unwrap());
    request.headers_mut().insert("origin", format!("http://127.0.0.1:{port}").parse().unwrap());
    tokio_tungstenite::connect_async(request).await.unwrap().0
}

#[tokio::test]
async fn a_page_with_an_earlier_copy_is_turned_away() {
    let root = support::temp_dir("life");
    let engine = support::engine(&root, &["note"]);
    let port = start(&engine).await;
    let live = engine.docs.open("note:d.note").await.unwrap();
    let shown = live.doc().get_or_insert_map("engine").get(&live.doc().transact(), "life");
    assert_eq!(shown.unwrap().to_string(&live.doc().transact()), live.life());

    let mut earlier = page(&engine, port, "note:d.note&life=another").await;
    let close = tokio::time::timeout(Duration::from_secs(2), earlier.next()).await.unwrap();
    let Some(Ok(tokio_tungstenite::tungstenite::Message::Close(Some(close)))) = close else {
        panic!("{close:?}");
    };
    assert_eq!(u16::from(close.code), 4409);

    let mut same = page(&engine, port, &format!("note:d.note&life={}", live.life())).await;
    let first = tokio::time::timeout(Duration::from_secs(2), same.next()).await.unwrap();
    assert!(first.unwrap().unwrap().is_binary());
}

#[tokio::test]
async fn a_page_hears_that_the_engine_is_there_when_nothing_happens() {
    let root = support::temp_dir("quiet");
    std::fs::write(root.join("d.note"), "abc").unwrap();
    let engine = support::engine(&root, &["note"]);
    let port = start(&engine).await;
    let mut page = page(&engine, port, "note:d.note").await;
    // What it starts with, the first beat with it.
    while let Ok(Some(_)) = tokio::time::timeout(Duration::from_secs(2), page.next()).await {}
    // y-websocket gives a connection up after 30 seconds without a word.
    let beat = tokio::time::timeout(Duration::from_secs(15), page.next()).await;
    assert!(beat.unwrap().unwrap().unwrap().is_binary());
}

#[tokio::test]
async fn a_page_that_asks_hears_when_its_words_are_in_the_file() {
    let root = support::temp_dir("saves");
    std::fs::write(root.join("d.note"), "abc").unwrap();
    let engine = support::engine(&root, &["note"]);
    let port = start(&engine).await;
    // What the page is told, with what the file holds at that moment.
    async fn told(socket: &mut Socket, root: &std::path::Path) -> (u8, String) {
        loop {
            let next = tokio::time::timeout(Duration::from_secs(5), socket.next()).await;
            let data = next.expect("a word on the save").unwrap().unwrap().into_data();
            if let [100, 1, saved] = data[..] {
                return (saved, std::fs::read_to_string(root.join("d.note")).unwrap());
            }
        }
    }
    let mut asks = page(&engine, port, "note:d.note&saves=1").await;
    let mut does_not = page(&engine, port, "note:d.note").await;
    assert_eq!(told(&mut asks, &root).await, (1, "abc".into()));

    let local = Doc::new();
    local.get_or_insert_text("body").insert(&mut local.transact_mut(), 0, "!");
    let update = local.transact().encode_state_as_update_v1(&StateVector::default());
    let message = Message::Sync(SyncMessage::Update(update)).encode_v1();
    asks.send(tokio_tungstenite::tungstenite::Message::Binary(message.into())).await.unwrap();
    assert_eq!(told(&mut asks, &root).await, (0, "abc".into()));
    let (saved, file) = told(&mut asks, &root).await;
    assert_eq!((saved, file.len()), (1, 4), "{file}");

    // Another page gets the change alone: y-websocket complains about a kind it does not know.
    while let Ok(Some(Ok(message))) =
        tokio::time::timeout(Duration::from_millis(300), does_not.next()).await
    {
        assert_ne!(message.into_data()[0], 100);
    }
}

#[tokio::test]
async fn a_page_that_leaves_takes_only_its_own_presence() {
    let root = support::temp_dir("presence");
    std::fs::write(root.join("d.note"), "abc").unwrap();
    let engine = support::engine(&root, &["note"]);
    let port = start(&engine).await;
    let live = engine.docs.open("note:d.note").await.unwrap();
    live.awareness().set_local_state("Claude").unwrap();
    let here = || {
        let mut names: Vec<String> =
            live.awareness().iter().filter_map(|(id, _)| live.awareness().state(id)).collect();
        names.sort();
        names
    };
    let expect = async |names: &[&str]| {
        for _ in 0..40 {
            if here() == names {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(here(), names);
    };
    let send = |data: Vec<u8>| tokio_tungstenite::tungstenite::Message::Binary(data.into());
    let state = |own: &Awareness| send(Message::Awareness(own.update().unwrap()).encode_v1());
    let person = |name: &str| {
        let mut own = Awareness::new(Doc::new());
        own.set_local_state(name).unwrap();
        own
    };
    // Pages send back what they hear, as y-websocket does.
    let all = || {
        let ids: Vec<_> = live.awareness().iter().map(|(id, _)| id).collect();
        send(Message::Awareness(live.awareness().update_with_clients(ids).unwrap()).encode_v1())
    };

    let (mut one, two) = (person("First"), person("Second"));
    let mut first = page(&engine, port, "note:d.note").await;
    first.send(state(&one)).await.unwrap();
    expect(&["Claude", "First"]).await;
    let mut second = page(&engine, port, "note:d.note").await;
    second.send(state(&two)).await.unwrap();
    expect(&["Claude", "First", "Second"]).await;
    second.send(all()).await.unwrap();
    // The first loses its connection, the second hears it go and says so again, and it comes back.
    first.close(None).await.unwrap();
    expect(&["Claude", "Second"]).await;
    second.send(all()).await.unwrap();
    let mut first = page(&engine, port, "note:d.note").await;
    for _ in 0..3 {
        one.set_local_state("First").unwrap();
    }
    first.send(state(&one)).await.unwrap();
    expect(&["Claude", "First", "Second"]).await;
    second.close(None).await.unwrap();
    expect(&["Claude", "First"]).await;

    // A page that comes back before its old connection is seen to be gone keeps its presence, and
    // takes it along when it leaves.
    let mut again = page(&engine, port, "note:d.note").await;
    one.set_local_state("First").unwrap();
    again.send(state(&one)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    first.close(None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    expect(&["Claude", "First"]).await;
    again.close(None).await.unwrap();
    expect(&["Claude"]).await;
}

#[tokio::test]
async fn a_page_hears_its_own_presence_so_that_an_idle_one_stays_connected() {
    let root = support::temp_dir("idle");
    std::fs::write(root.join("d.note"), "abc").unwrap();
    let engine = support::engine(&root, &["note"]);
    let port = start(&engine).await;
    let mut page = page(&engine, port, "note:d.note").await;
    let mut own = Awareness::new(Doc::new());
    let mut hears = async |own: &Awareness| {
        let state = Message::Awareness(own.update().unwrap()).encode_v1();
        page.send(tokio_tungstenite::tungstenite::Message::Binary(state.clone().into()))
            .await
            .unwrap();
        let heard = async {
            while let Some(Ok(message)) = page.next().await {
                if message.into_data() == state {
                    return true;
                }
            }
            false
        };
        tokio::time::timeout(Duration::from_millis(500), heard).await.unwrap_or(false)
    };
    own.set_local_state("First").unwrap();
    assert!(hears(&own).await);
    // Said again with nothing new but the time.
    own.set_local_state("First").unwrap();
    assert!(hears(&own).await);
    // What it hears and sends back goes no further, or it would go round for ever.
    assert!(!hears(&own).await);
}

#[tokio::test]
async fn a_second_engine_shares_the_hub_and_its_embeds() {
    let root = support::temp_dir("hub");
    std::fs::write(root.join("e.sheet"), "rows").unwrap();
    let hub = support::engine(&root, &["deck"]);
    assert_eq!(canvas_engine::hub::start(&hub).await.unwrap(), canvas_engine::hub::Role::Hub);
    let hub_port = hub.addr().unwrap().port();

    // Pretend the hub file came from another process: the spoke checks the pid is alive.
    let spoke = support::engine(&root, &["sheet"]);
    let mut info = canvas_engine::hub::read_hub(&root).unwrap();
    info.pid = std::process::id(); // same process in a test, so start() would skip it
    let role = start_as_spoke(&spoke, info.clone()).await;
    assert_eq!(role, canvas_engine::hub::Role::Spoke);
    assert_eq!(spoke.public_page().0, hub_port, "the spoke links to the hub's page");
    assert_eq!(hub.spokes.kinds(), vec!["sheet".to_string()]);

    // The hub draws the spoke's kind through the spoke.
    let view = hub
        .embed(
            &canvas_engine::EmbedRef { kind: "sheet".into(), src: "e.sheet".into(), view: None },
            100.0,
            30.0,
        )
        .await;
    assert!(view.svg.contains("rows"), "{}", view.svg);

    // The spoke draws the hub's kind through the hub, and one that nobody has not at all.
    std::fs::write(root.join("e.deck"), "slides").unwrap();
    let draw = async |kind: &str| {
        let src = format!("e.{kind}");
        let block = canvas_engine::EmbedRef { kind: kind.into(), src, view: None };
        spoke.embed(&block, 100.0, 30.0).await
    };
    assert!(draw("deck").await.svg.contains("slides"));
    let missing = draw("motion").await.problem.unwrap();
    assert!(missing.contains("Install the motion canvas"), "{missing}");

    // And forwards the spoke's routes and WebSocket behind the hub's own token.
    let (status, body) =
        get(hub_port, &format!("/api/embed?kind=sheet&src=e.sheet&token={}", hub.token()), &[])
            .await;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("rows"));
}

#[tokio::test]
async fn every_canvas_has_its_own_page_on_the_hub() {
    let root = support::temp_dir("pages");
    let hub = support::engine(&root, &["deck"]);
    let port = start(&hub).await;
    let spoke = support::engine(&root, &["sheet"]);
    start_as_spoke(&spoke, canvas_engine::hub::read_hub(&root).unwrap()).await;

    // Each engine links to its own page, on the hub's port and with the hub's token.
    let token = hub.token();
    assert_eq!(hub.link("a=1"), format!("http://127.0.0.1:{port}/k/deck/?token={token}&a=1"));
    assert_eq!(spoke.link(""), format!("http://127.0.0.1:{port}/k/sheet/?token={token}"));
    let cookie = format!("canvas_token_{port}={token}");
    for kind in ["deck", "sheet"] {
        let (status, page) = get(port, &format!("/k/{kind}/?token={token}"), &[]).await;
        assert_eq!(status, 200);
        assert!(page.contains(&format!("<p>{kind} canvas</p>")), "{page}");
        // One cookie, for the port the person opened.
        assert_eq!(page.matches("set-cookie:").count(), 1, "{page}");
        assert!(page.contains(&cookie), "{page}");
        let signed_in = [("Cookie", cookie.as_str())];
        let (status, script) = get(port, &format!("/k/{kind}/assets/app.js"), &signed_in).await;
        assert_eq!(status, 200);
        assert!(script.contains(&format!("// {kind} page")), "{script}");
        // A file that is not there is not the page, and nothing leads out of the page's folder.
        for file in ["assets/gone.js", "../../a.deck", "%2e%2e/index.html"] {
            let (status, _) = get(port, &format!("/k/{kind}/{file}"), &signed_in).await;
            assert_eq!(status, 404, "{file}");
        }
        // Someone who follows such a link gets a page that leads on, not a line of text.
        let accepts = [signed_in[0], ("Accept", "text/html,*/*;q=0.8")];
        let (status, lost) = get(port, &format!("/k/{kind}/nope"), &accepts).await;
        assert_eq!(status, 404);
        assert!(lost.contains("<h1>This page is not here</h1>"), "{lost}");
        assert!(lost.contains(&format!("<a href=\"/k/{kind}/\">All files</a>")), "{lost}");
        let (status, moved) = get(port, &format!("/k/{kind}?a=1"), &signed_in).await;
        assert_eq!(status, 307);
        assert!(moved.contains(&format!("location: /k/{kind}/?a=1\r\n")), "{moved}");
        assert_eq!(get(port, &format!("/k/{kind}/"), &[]).await.0, 401);
    }
    // An address outside every canvas's folder gets that page too, since the canvas's own would open
    // without its files.
    let reads = [("Cookie", cookie.as_str()), ("Accept", "text/html,*/*;q=0.8")];
    for wrong in ["/boards/plan", "/nope"] {
        let (status, lost) = get(port, wrong, &reads).await;
        assert_eq!(status, 404, "{wrong}");
        assert!(lost.contains("<h1>This page is not here</h1>"), "{lost}");
    }
    // A page asked for just before its engine registers waits for it, as after a hub took over.
    let late = support::engine(&root, &["doc"]);
    let info = canvas_engine::hub::read_hub(&root).unwrap();
    let signed_in = [("Cookie", cookie.as_str())];
    let (page, _) = tokio::join!(get(port, "/k/doc/", &signed_in), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        start_as_spoke(&late, info).await
    });
    assert!(page.1.contains("<p>doc canvas</p>"), "{}", page.1);
    let accepts = [("Cookie", cookie.as_str()), ("Accept", "text/html,*/*;q=0.8")];
    let gone = get(port, "/k/motion/", &accepts).await;
    assert_eq!(gone.0, 404);
    assert!(gone.1.contains("not running"), "{}", gone.1);
    assert!(gone.1.contains("<a href=\"/k/home/\">All files</a>"), "{}", gone.1);
    // Links from before still open the page of the engine that has the port.
    let (status, page) = get(port, &format!("/?token={token}"), &[]).await;
    assert_eq!(status, 200);
    assert!(page.contains("<p>deck canvas</p>"));
}

/// `hub::start` skips a hub file written by its own process, so the test registers directly.
async fn start_as_spoke(
    spoke: &Arc<canvas_engine::Engine>,
    info: canvas_engine::hub::HubInfo,
) -> canvas_engine::hub::Role {
    canvas_engine::hub::start_spoke_for_test(spoke, info).await.unwrap()
}

#[tokio::test]
async fn a_failed_request_keeps_a_spoke_that_still_runs() {
    let root = support::temp_dir("flaky");
    let hub = support::engine(&root, &["deck"]);
    let hub_port = start(&hub).await;
    // A spoke that drops every connection without answering.
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let flaky = tokio::spawn(async move {
        loop {
            drop(listener.accept().await);
        }
    });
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
    let path = format!("/api/sheet/cells?token={}", hub.token());
    assert_eq!(get(hub_port, &path, &[]).await.0, 502);
    assert_eq!(hub.spokes.kinds(), ["sheet"], "one failed request does not remove it");

    // Once nothing listens on its port it has stopped, and the hub forgets it.
    flaky.abort();
    let _ = flaky.await;
    assert_eq!(get(hub_port, &path, &[]).await.0, 502);
    assert!(hub.spokes.kinds().is_empty());
}

#[tokio::test]
async fn two_projects_stay_signed_in_side_by_side() {
    let sign_in = |engine: Arc<canvas_engine::Engine>| async move {
        let port = start(&engine).await;
        let (_, page) = get(port, &format!("/?token={}", engine.token()), &[]).await;
        let set = page.lines().find_map(|l| l.strip_prefix("set-cookie: ")).unwrap().to_string();
        let (name, value) = set.split(';').next().unwrap().split_once('=').unwrap();
        (port, name.to_string(), value.to_string())
    };
    let first = support::engine(&support::temp_dir("cookie-a"), &["note"]);
    let second = support::engine(&support::temp_dir("cookie-b"), &["note"]);
    // A browser keeps one cookie of each name for 127.0.0.1, whatever the port.
    let mut jar = std::collections::BTreeMap::new();
    let mut ports = Vec::new();
    for engine in [first, second] {
        let (port, name, value) = sign_in(engine).await;
        jar.insert(name, value);
        ports.push(port);
    }
    let cookies = jar.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
    for port in ports {
        assert_eq!(get(port, "/", &[("Cookie", &cookies)]).await.0, 200);
    }
}
