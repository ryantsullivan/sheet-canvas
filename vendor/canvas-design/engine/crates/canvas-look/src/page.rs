//! Runs a design: `js/runtime.js` in the JavaScript engine, with layout answered by the painter.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

use boa_engine::{
    Context, JsArgs, JsError, JsNativeError, JsResult, JsString, JsValue, Module, NativeFunction,
    Source,
    builtins::promise::PromiseState,
    context::time::FixedClock,
    js_string,
    module::{ModuleLoader, ModuleRequest, Referrer},
};
use serde::Deserialize;

use crate::{Artboard, LookError, Picture, broken, paint};

const RUNTIME: &str = include_str!("../js/runtime.js");
const REACT: [&str; 4] = ["react", "react-dom", "react-dom/client", "react/jsx-runtime"];
const ENTRY: &str =
    "import * as design from 'look:artboard';\n__look.mount(design.default, __setup.props);";
/// How long a design gets to settle, in its own time: charts and entry animations finish in this.
const SETTLE_MS: u32 = 2_000;

/// What the page says at the end. See `result` in `js/page.js`.
#[derive(Deserialize)]
struct Outcome {
    html: String,
    body: String,
    css: String,
    /// Nothing was drawn at all.
    empty: bool,
    errors: Vec<String>,
    gaps: Vec<String>,
    locales: Vec<String>,
    zones: Vec<String>,
    /// The `data-dc-id` of each element that has one, by number, in the order of the page.
    names: Vec<(u32, String)>,
    /// The links to an address: their numbers, their `data-dc-id` or that of what they are in, and where to.
    leads: Vec<paint::Leading>,
}

pub(crate) fn draw(artboard: &Artboard) -> Result<Picture, LookError> {
    paint::start(artboard)?;
    let outcome = run(artboard)?;
    if outcome.empty && !outcome.errors.is_empty() {
        return Err(LookError::Design(outcome.errors.join("\n")));
    }
    let html = document(&outcome.html, &outcome.body);
    paint::with(|painter| {
        for gap in &outcome.gaps {
            painter.note(match gap.split_once(' ') {
                Some(("file", name)) => paint::not_given(name),
                Some((_, name)) => format!("The image {name} in an <svg> is left out."),
                None if gap == "network" => {
                    "The design asked for something over the network, which \
                     a picture has none of, so it is drawn as if that failed."
                        .into()
                }
                None => format!("What a {gap} shows is left out."),
            });
        }
        for locale in &outcome.locales {
            painter
                .note(format!("Dates, numbers and names for {locale} are written as in English."));
        }
        for zone in &outcome.zones {
            painter.note(format!("Times for {zone} are written in this machine's time zone."));
        }
        painter.restyle(&outcome.css);
        let names = artboard.parts.then_some((outcome.names, outcome.leads));
        let painted = painter.paint(&html, artboard.whole, names, artboard.svg)?;
        let missing = std::mem::take(&mut painter.missing);
        let styles = std::mem::take(&mut painter.lost);
        let unwritten = std::mem::take(&mut painter.unwritten);
        Ok(Picture { missing, styles, unwritten, errors: outcome.errors, ..painted })
    })?
}

fn document(html: &str, body: &str) -> String {
    format!("<!doctype html>{html}{body}</html>")
}

/// The modules a design can import, and no others.
#[derive(Default)]
struct Modules(RefCell<HashMap<String, Module>>);

impl ModuleLoader for Modules {
    async fn load_imported_module(
        self: Rc<Self>,
        _: Referrer,
        request: ModuleRequest,
        _: &RefCell<&mut Context>,
    ) -> JsResult<Module> {
        let name = request.specifier().to_std_string_escaped();
        self.0.borrow().get(&name).cloned().ok_or_else(|| {
            JsNativeError::typ()
                .with_message(format!("nothing can be imported from \"{name}\""))
                .into()
        })
    }
}

fn string(args: &[JsValue], at: usize, context: &mut Context) -> JsResult<String> {
    Ok(args.get_or_undefined(at).to_string(context)?.to_std_string_escaped())
}

fn style(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let (id, name) = (string(args, 0, context)?, string(args, 1, context)?);
    let value = paint::with(|painter| painter.style(&id, &name)).ok().flatten();
    Ok(JsString::from(value.unwrap_or_default()).into())
}

fn natural_size(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let (name, data) = (string(args, 0, context)?, string(args, 1, context)?);
    let size = paint::with(|painter| painter.natural_size(&name, &data)).ok().flatten();
    let size = size.map(|(width, height)| format!("{width} {height}"));
    Ok(JsString::from(size.unwrap_or_default()).into())
}

/// The name of this machine's time zone, which dates are written in.
fn zone() -> String {
    let named = |text: &str| {
        let name = text.rsplit_once("zoneinfo/").map_or(text, |(_, name)| name);
        name.trim_start_matches(':').to_owned()
    };
    match std::env::var("TZ") {
        Ok(name) if !name.is_empty() => named(&name),
        #[cfg(windows)]
        _ => iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into()),
        #[cfg(not(windows))]
        _ => std::fs::read_link("/etc/localtime")
            .map_or_else(|_| "UTC".into(), |path| named(&path.to_string_lossy())),
    }
}

fn layout(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let (html, css) = (string(args, 0, context)?, string(args, 1, context)?);
    let measure = |painter: &mut paint::Painter| {
        painter.restyle(&css);
        painter.measure(&html)
    };
    paint::with(measure)
        .flatten()
        .map(|json| JsString::from(json).into())
        .map_err(|error| JsNativeError::error().with_message(error.to_string()).into())
}

fn run(artboard: &Artboard) -> Result<Outcome, LookError> {
    let modules = Rc::new(Modules::default());
    // Dates start from today and then move with the page's own time.
    let today = SystemTime::now().duration_since(UNIX_EPOCH).map_err(broken)?;
    let clock = Rc::new(FixedClock::from_millis(today.as_millis() as u64));
    let mut context = Context::builder()
        .module_loader(modules.clone())
        .clock(clock.clone())
        .build()
        .map_err(broken)?;
    let limits = context.runtime_limits_mut();
    limits.set_recursion_limit(2_000);
    limits.set_stack_size_limit(1 << 20);

    let setup = serde_json::json!({
        "width": artboard.width, "height": artboard.height, "dark": artboard.dark,
        "attributes": artboard.attributes, "props": artboard.props,
        "images": artboard.assets.keys().collect::<Vec<_>>(), "zone": zone(),
    });
    context
        .register_global_callable(js_string!("__layout"), 1, NativeFunction::from_fn_ptr(layout))
        .map_err(broken)?;
    context
        .register_global_callable(js_string!("__style"), 2, NativeFunction::from_fn_ptr(style))
        .map_err(broken)?;
    context
        .register_global_callable(
            js_string!("__natural_size"),
            2,
            NativeFunction::from_fn_ptr(natural_size),
        )
        .map_err(broken)?;
    eval(&format!("globalThis.__setup = {setup}"), &mut context).map_err(broken)?;
    eval(RUNTIME, &mut context).map_err(broken)?;

    let add = |name: &str, code: &str, context: &mut Context| {
        let source = Source::from_reader(code.as_bytes(), Some(std::path::Path::new(name)));
        let module = Module::parse(source, None, context)?;
        modules.0.borrow_mut().insert(name.to_owned(), module);
        JsResult::Ok(())
    };
    for name in REACT {
        let code = text(&format!("__look.source('{name}')"), &mut context).map_err(broken)?;
        add(name, &code, &mut context).map_err(broken)?;
    }
    for name in artboard.assets.keys() {
        let code = format!("export default {}", serde_json::json!(name));
        add(name, &code, &mut context).map_err(broken)?;
    }
    let code = [("look:artboard", artboard.code.as_str()), ("look:entry", ENTRY)];
    let given = artboard.modules.iter().map(|(name, code)| (name.as_str(), code.as_str()));
    for (name, code) in given.chain(code) {
        add(name, code, &mut context).map_err(|error| threw(error, &mut context))?;
    }

    let entry = modules.0.borrow()["look:entry"].clone();
    let mounted = entry.load_link_evaluate(&mut context);
    context.run_jobs().map_err(|error| threw(error, &mut context))?;
    match mounted.state() {
        PromiseState::Fulfilled(_) => {}
        PromiseState::Rejected(why) => {
            return Err(threw(JsError::from_opaque(why), &mut context));
        }
        PromiseState::Pending => {
            return Err(LookError::Design("It waits for something that never comes.".into()));
        }
    }

    // One thing at a time, so that promises settle in between as they do in a browser.
    let mut now = 0;
    loop {
        let step = |code: &str, context: &mut Context| {
            let value = eval(code, context)?;
            context.run_jobs()?;
            value.to_number(context)
        };
        let due = step(&format!("__look.due({SETTLE_MS})"), &mut context)
            .map_err(|error| threw(error, &mut context))?;
        let more = if due < 0.0 {
            step("__look.tell()", &mut context).map(|told| told > 0.0)
        } else {
            clock.forward((due as u64).saturating_sub(now));
            now = due as u64;
            step("__look.turn()", &mut context).map(|_| true)
        };
        let more = more.map_err(|error| threw(error, &mut context))?;
        let again = step(&format!("__look.due({SETTLE_MS})"), &mut context);
        if !more && again.is_ok_and(|due| due < 0.0) {
            break;
        }
    }
    let result = text("__look.result()", &mut context).map_err(broken)?;
    serde_json::from_str(&result).map_err(broken)
}

fn eval(code: &str, context: &mut Context) -> JsResult<JsValue> {
    context.eval(Source::from_bytes(code))
}

fn text(code: &str, context: &mut Context) -> JsResult<String> {
    Ok(eval(code, context)?.to_string(context)?.to_std_string_escaped())
}

fn threw(error: JsError, context: &mut Context) -> LookError {
    let text = error.into_opaque(context).and_then(|value| value.to_string(context));
    LookError::Design(match text {
        Ok(text) => text.to_std_string_escaped(),
        Err(_) => "It threw something that is not an error.".into(),
    })
}
