//! Runs a scene's code in the engine: `js/runtime.js` holds the player that a page runs too, and the
//! host here answers what a page would ask the browser.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::Rc,
};

use boa_engine::{
    Context, JsArgs, JsError, JsNativeError, JsObject, JsResult, JsString, JsValue, Module,
    NativeFunction, Source,
    builtins::promise::PromiseState,
    js_string,
    module::{ModuleLoader, ModuleRequest, Referrer},
    object::builtins::JsFunction,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    RenderError, bytes,
    paint::{FontFace, Painter},
};

const RUNTIME: &str = include_str!("../js/runtime.js");
/// The modules that are built in.
const BUILT_IN: [&str; 3] = ["react", "react/jsx-runtime", "@motion"];

/// Everything a scene is drawn from. Nothing else is read.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene {
    /// The compiled scene: an ES module whose default export draws SVG.
    pub code: String,
    /// The text of its timeline file.
    pub timeline: String,
    /// The size of the frame in the scene's pixels.
    pub width: u32,
    pub height: u32,
    /// How long it lasts, in seconds.
    pub length: f64,
    /// Other ES modules by the name the scene imports them with, such as `@kit`. React and `@motion`
    /// are built in.
    pub modules: BTreeMap<String, String>,
    /// Images by the name the scene imports them with. The import gives an address for `href`.
    #[serde(with = "bytes::files")]
    pub images: BTreeMap<String, Vec<u8>>,
    pub fonts: Vec<FontFace>,
    /// The frames of its films. [`Ffmpeg::footage`](crate::Ffmpeg::footage) puts them here.
    pub films: Vec<crate::Reel>,
    /// What the kit adds: `{ "presets": {}, "eases": {} }`.
    pub kit: serde_json::Value,
    /// The colour behind the scene, as `#rrggbb`. See-through when missing.
    pub background: Option<String>,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            code: String::new(),
            timeline: crate::Timeline::default().to_json(),
            width: 1920,
            height: 1080,
            length: 5.0,
            modules: BTreeMap::new(),
            images: BTreeMap::new(),
            fonts: Vec::new(),
            films: Vec::new(),
            kit: json!({}),
            background: None,
        }
    }
}

impl Scene {
    /// What the player is started with, besides the code: `SceneInput` in `src/motion/player.ts`.
    pub(crate) fn input(&self) -> Result<serde_json::Value, RenderError> {
        // What the format refuses would play as something else than it says.
        crate::Timeline::parse(&self.timeline)
            .map_err(|error| RenderError::Timeline(error.to_string()))?;
        let timeline: serde_json::Value = serde_json::from_str(&self.timeline).map_err(broken)?;
        Ok(json!({
            "timeline": timeline, "kit": self.kit,
            "width": self.width, "height": self.height, "length": self.length,
        }))
    }
}

/// What a scene is that its frames do not show.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notes {
    /// The tracks for which the scene draws no element on any of the frames.
    pub unused: Vec<String>,
    /// The elements it draws that only the browser path can show: HTML, and `<animate>` and its kind.
    pub html: Vec<String>,
    /// What else is left out, in sentences.
    pub missing: Vec<String>,
}

impl Notes {
    /// Add what another process says about its share of the frames.
    pub(crate) fn add(&mut self, more: Self) {
        self.unused.retain(|id| more.unused.contains(id));
        let all = [(&mut self.html, more.html), (&mut self.missing, more.missing)];
        for (had, more) in all {
            had.extend(more);
            had.sort();
            had.dedup();
        }
    }
}

/// A scene that is running. Any frame can be asked for, in any order.
pub(crate) struct Playing {
    context: Context,
    frame: JsFunction,
    browser_only: JsFunction,
    html: BTreeSet<String>,
    missing: JsFunction,
    /// The tracks that had no element on the frames so far. Nothing before the first.
    unused: Option<Vec<String>>,
    pub painter: Rc<Painter>,
}

/// The modules a scene can import, and no others.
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
            let why = format!("nothing can be imported from \"{name}\"");
            JsNativeError::typ().with_message(why).into()
        })
    }
}

impl Playing {
    pub fn start(scene: &Scene) -> Result<Self, RenderError> {
        let painter = Rc::new(Painter::new(&scene.fonts, &scene.images, &scene.films)?);
        let modules = Rc::new(Modules::default());
        let mut context =
            Context::builder().module_loader(modules.clone()).build().map_err(broken)?;
        let limits = context.runtime_limits_mut();
        limits.set_recursion_limit(2_000);
        limits.set_stack_size_limit(1 << 20);
        let ruler = painter.clone();
        // SAFETY: the closure holds nothing that the collector has to know of.
        let measure = unsafe {
            NativeFunction::from_closure(move |_, args, context| measure(&ruler, args, context))
        };
        context.register_global_callable(js_string!("__measure"), 2, measure).map_err(broken)?;
        context.eval(Source::from_bytes(RUNTIME)).map_err(broken)?;

        let add = |name: &str, code: &str, context: &mut Context| {
            let source = Source::from_reader(code.as_bytes(), Some(std::path::Path::new(name)));
            let module = Module::parse(source, None, context)?;
            modules.0.borrow_mut().insert(name.to_owned(), module.clone());
            JsResult::Ok(module)
        };
        for name in BUILT_IN {
            let code = context
                .eval(Source::from_bytes(&format!("__motion.source({})", json!(name))))
                .and_then(|text| text.to_string(&mut context))
                .map_err(broken)?;
            add(name, &code.to_std_string_escaped(), &mut context).map_err(broken)?;
        }
        for name in scene.images.keys() {
            let code = format!("export default {}", json!(name));
            add(name, &code, &mut context).map_err(broken)?;
        }
        for (name, code) in &scene.modules {
            add(name, code, &mut context).map_err(|error| threw(error, &mut context))?;
        }
        let module =
            add("scene", &scene.code, &mut context).map_err(|error| threw(error, &mut context))?;
        let loaded = module.load_link_evaluate(&mut context);
        context.run_jobs().map_err(|error| threw(error, &mut context))?;
        match loaded.state() {
            PromiseState::Fulfilled(_) => {}
            PromiseState::Rejected(why) => {
                return Err(threw(JsError::from_opaque(why), &mut context));
            }
            PromiseState::Pending => {
                return Err(RenderError::Scene("It waits for something that never comes.".into()));
            }
        }

        let input = JsValue::from_json(&scene.input()?, &mut context).map_err(broken)?;
        let player = context
            .eval(Source::from_bytes("__motion"))
            .and_then(|player| player.to_object(&mut context))
            .map_err(broken)?;
        let main = module
            .namespace(&mut context)
            .get(js_string!("default"), &mut context)
            .map_err(broken)?;
        method(&player, "start", &mut context)?
            .call(&JsValue::undefined(), &[main, input], &mut context)
            .map_err(|error| threw(error, &mut context))?;
        let frame = method(&player, "frame", &mut context)?;
        let browser_only = method(&player, "browserOnly", &mut context)?;
        let missing = method(&player, "missing", &mut context)?;
        let html = BTreeSet::new();
        Ok(Self { context, frame, browser_only, html, missing, unused: None, painter })
    }

    /// The scene as it is at a time, as an SVG document.
    pub fn frame(&mut self, time: f64) -> Result<String, RenderError> {
        let context = &mut self.context;
        let text = self
            .frame
            .call(&JsValue::undefined(), &[time.into()], context)
            .and_then(|text| text.to_string(context))
            .map(|text| text.to_std_string_lossy())
            .map_err(|error| threw(error, context))?;
        if self.unused.as_ref().is_none_or(|unused| !unused.is_empty()) {
            let missing = self.missing.call(&JsValue::undefined(), &[], context);
            let missing = missing.and_then(|names| list(&names, context)).map_err(broken)?;
            match &mut self.unused {
                Some(unused) => unused.retain(|id| missing.contains(id)),
                None => self.unused = Some(missing),
            }
        }
        if ["<foreignObject", "<animate", "<set"].iter().any(|name| text.contains(name)) {
            let html = self.browser_only.call(&JsValue::undefined(), &[], context);
            self.html.extend(html.and_then(|names| list(&names, context)).map_err(broken)?);
        }
        Ok(text)
    }

    /// What the frames so far do not show.
    pub fn notes(&self) -> Notes {
        Notes {
            unused: self.unused.clone().unwrap_or_default(),
            html: self.html.iter().cloned().collect(),
            missing: self.painter.notes(),
        }
    }
}

/// The texts in a list.
fn list(value: &JsValue, context: &mut Context) -> JsResult<Vec<String>> {
    let names = value.to_json(context)?;
    Ok(names.and_then(|names| serde_json::from_value(names).ok()).unwrap_or_default())
}

fn method(of: &JsObject, name: &str, context: &mut Context) -> Result<JsFunction, RenderError> {
    let value = of.get(JsString::from(name), context).map_err(broken)?;
    let function = value.as_object().and_then(|object| JsFunction::from_object(object.clone()));
    function.ok_or_else(|| RenderError::Renderer(format!("the player has no {name}")))
}

fn measure(painter: &Painter, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let svg = args.get_or_undefined(0).to_string(context)?.to_std_string_lossy();
    let count = args.get_or_undefined(1).to_length(context)?;
    painter
        .measure(&svg, count as usize)
        .map(|answers| JsString::from(json!(answers).to_string()).into())
        .map_err(|error| JsNativeError::error().with_message(error.to_string()).into())
}

fn broken(error: impl std::fmt::Display) -> RenderError {
    RenderError::Renderer(error.to_string())
}

fn threw(error: JsError, context: &mut Context) -> RenderError {
    let text = error.into_opaque(context).and_then(|value| value.to_string(context));
    RenderError::Scene(match text {
        Ok(text) => text.to_std_string_lossy(),
        Err(_) => "It threw something that is not an error.".into(),
    })
}
