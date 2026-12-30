//! Brand kits: finding the installed kit plugins and reading them.
//!
//! A kit plugin has `kit/kit.json` at its root (the format is in `docs/KITS.md`; the checks here say
//! the same things as `validateKit` in `src/kit/validate.ts`). Nothing in a canvas names a brand: it
//! lists the kits it finds, and the plugin's version is the kit's pin.
//!
//! Claude Code has no public contract for where plugins live, so this reads what a real install
//! leaves on disk and treats every part of it as optional:
//!
//! - `<config>/plugins/installed_plugins.json` lists marketplace installs with their paths. It also
//!   keeps disabled plugins and other projects' plugins, so `enabledPlugins` in the settings files
//!   and each entry's `projectPath` are checked too. A plugin from a marketplace that is a folder on
//!   this machine is read from that folder, as Claude Code does, not from the cached copy.
//! - `<config>/plugins/synced/<account>/<plugin>` holds plugins synced from the person's account.
//!   They are not in the list; settings call them `<name>@synced`. Folders of other accounts stay
//!   behind after a switch, so only the one synced last is read.
//! - Without a list, the plugin folders are scanned, and so are this plugin's neighbours (plugins
//!   loaded from folders side by side). Versions Claude Code marked `.orphaned_at` are skipped.
//!
//! A kit found nowhere else can always be named by a path: `<NAME>_KIT_PATH` or `CANVAS_KIT_PATH`, or
//! `kitDev` in the project's own settings ([`KitSettings`]).

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::EngineConfig;

mod check;
mod look;
mod settings;

pub use check::{KitCheck, check_kit, is_plain_svg};
pub use look::{CONTRAST_PAIRS, ContrastFailure, css_value, css_variables, is_safe_css};
pub use settings::{KitSettings, PROJECT_CONFIG, accepts, change_project_config};

/// Where to look for kits.
#[derive(Clone, Debug, Default)]
pub struct KitSearch {
    /// Claude Code's config folder, usually `~/.claude`.
    pub config_dir: Option<PathBuf>,
    /// The folder of the settings an organization manages for the machine
    /// (`managed-settings.json` and `managed-settings.d/`). They win over every other settings file.
    pub managed_dir: Option<PathBuf>,
    /// The project, for its settings and for plugins installed only in one project.
    pub root: Option<PathBuf>,
    /// This plugin's own folder, whose neighbours are looked at when there is no install list.
    pub plugin_root: Option<PathBuf>,
    /// A kit folder (or a kit plugin's folder) named by hand. It wins over an installed kit with
    /// the same id.
    pub local: Option<PathBuf>,
}

impl KitSearch {
    /// The places Claude Code tells a plugin about: `CLAUDE_CONFIG_DIR` (else `~/.claude`),
    /// `CLAUDE_PLUGIN_ROOT`, the project in `config`, and `<NAME>_KIT_PATH` or `CANVAS_KIT_PATH`.
    /// A relative kit path is relative to the project.
    pub fn from_env(config: &EngineConfig) -> Self {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let local =
            var(&format!("{}_KIT_PATH", config.env_prefix())).or_else(|| var("CANVAS_KIT_PATH"));
        Self {
            config_dir: var("CLAUDE_CONFIG_DIR")
                .or_else(|| crate::os::home().map(|home| home.join(".claude"))),
            managed_dir: Some(crate::os::managed_settings()),
            root: Some(config.root.clone()),
            plugin_root: var("CLAUDE_PLUGIN_ROOT"),
            local: local.map(|path| config.root.join(path)),
        }
    }
}

/// How a kit was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum KitSource {
    /// An installed kit plugin.
    Plugin,
    /// The folder named by the kit path setting, or by the project's `kitDev`.
    Local,
}

/// A font face the kit bundles.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KitFont {
    pub family: String,
    /// A `.woff2` file, relative to `kit.json`.
    pub file: String,
    /// One weight (`400`) or a variable range (`100 900`).
    pub weight: String,
    pub italic: bool,
}

/// React components a design is drawn with, built so that a page can load them as they are.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KitComponents {
    /// What a design imports them from, such as `@kit`.
    pub import: String,
    /// A `.json` file listing every component with its props.
    pub catalog: String,
    /// One ES module, with React left outside.
    pub module: String,
    /// The stylesheet a page loads with the module: fonts, tokens and component styles.
    pub styles: String,
}

/// A checked `kit.json` and where it is. Every path in it is relative to `dir`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Kit {
    pub id: String,
    pub label: String,
    pub version: String,
    pub source: KitSource,
    /// The kit plugin's name, or the folder's name.
    pub plugin: String,
    /// The folder holding `kit.json`.
    #[serde(skip)]
    pub dir: PathBuf,
    /// Token files by theme: `light`, `dark` and `base`, each optional.
    pub tokens: BTreeMap<String, String>,
    pub fonts: Vec<KitFont>,
    pub logo: Option<String>,
    pub icons: Option<String>,
    /// Add-on folders by canvas: `doc`, `deck`, `sheet`, `design`, `motion`.
    pub canvases: BTreeMap<String, String>,
    /// One or two sentences on the look, for choosing between kits.
    pub description: Option<String>,
    pub components: Option<KitComponents>,
    /// More modules a design may import, by name. Each is a `.js` file.
    pub import_map: BTreeMap<String, String>,
    /// What a checker enforces, as a `.json` file.
    pub rules: Option<String>,
    /// How to design with the kit, as a `.md` file for Claude and for people.
    pub guide: Option<String>,
    /// Which optional parts were left out because something in them is wrong, as plain sentences.
    pub warnings: Vec<String>,
}

/// A kit that was found but cannot be used, with the reasons as plain sentences.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KitProblem {
    pub source: KitSource,
    /// The plugin's name, or the folder's name.
    pub name: String,
    /// The id in `kit.json`, when it has one.
    pub id: Option<String>,
    pub errors: Vec<String>,
}

/// What a search found: the usable kits, one per id and ordered by label, and the rest.
#[derive(Clone, Debug, Default, Serialize)]
pub struct FoundKits {
    pub kits: Vec<Kit>,
    pub problems: Vec<KitProblem>,
    /// What the project says about its kits, and what is wrong with how it says so.
    pub settings: KitSettings,
}

/// Every installed kit, plus the local ones; in a project locked to a kit, only that kit. Reads the disk each time, so a changed local kit shows
/// on the next call. Unreadable folders are skipped and never an error.
pub fn discover(search: &KitSearch) -> FoundKits {
    let mut kits: BTreeMap<String, Kit> = BTreeMap::new();
    let mut problems = Vec::new();
    let mut seen = HashSet::new();
    for root in plugin_roots(search) {
        let Ok(real) = root.canonicalize() else { continue };
        // Only a plugin with a kit/kit.json is a kit plugin; others may use the folder's name.
        if !seen.insert(real.clone()) || !real.join("kit/kit.json").is_file() {
            continue;
        }
        match load(&real.join("kit"), KitSource::Plugin) {
            // Two copies of one kit (two scopes, or two marketplaces): the newer version wins.
            Ok(kit) => match kits.get(&kit.id) {
                Some(old) if !newer(&kit.version, &old.version) => {}
                _ => {
                    kits.insert(kit.id.clone(), kit);
                }
            },
            Err(problem) => problems.push(problem),
        }
    }
    // Kits the project is making, then the one named by hand, which wins over them all.
    let settings = search.root.as_deref().map(KitSettings::read).unwrap_or_default();
    for path in settings.dev.iter().chain(&search.local) {
        match load(&kit_folder(path), KitSource::Local) {
            Ok(kit) => {
                kits.insert(kit.id.clone(), kit);
            }
            Err(problem) => problems.push(problem),
        }
    }
    // A broken installed copy does not matter when another copy of the same kit works.
    problems.retain(|p| {
        p.source == KitSource::Local || !p.id.as_ref().is_some_and(|id| kits.contains_key(id))
    });
    if let Some(only) = settings.kit.as_deref().filter(|_| settings.locked) {
        kits.retain(|id, _| id == only);
        problems.retain(|p| p.id.as_deref().is_none_or(|id| id == only));
    }
    let mut kits: Vec<Kit> = kits.into_values().collect();
    kits.sort_by_key(|kit| kit.label.to_lowercase());
    FoundKits { kits, problems, settings }
}

/// The folders of the plugins that are installed and switched on here.
fn plugin_roots(search: &KitSearch) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let plugins = search.config_dir.as_ref().map(|dir| dir.join("plugins"));
    let switches = switches(search, search.root.as_deref());
    let is_off = |id: &str| switches.get(id) == Some(&false);

    let read = |file: &str| read_json(&plugins.as_ref()?.join(file));
    if let Some(list) = read("installed_plugins.json") {
        let marketplaces = read("known_marketplaces.json").unwrap_or_default();
        for (id, entry) in installs(&list) {
            let project = entry.get("projectPath").and_then(Value::as_str).map(Path::new);
            let elsewhere = match (project, &search.root) {
                (Some(project), Some(root)) => !is_inside(root, project),
                _ => false,
            };
            // A project's plugin is on only while the project's settings say so. One the person
            // installed for themselves stays offered unless it is switched off.
            let on = match project {
                // The canvas may run in a folder below the project the plugin was installed for.
                Some(project) => self::switches(search, Some(project)).get(id) == Some(&true),
                None => true,
            } && !is_off(id);
            if elsewhere || !on {
                continue;
            }
            let cached = entry.get("installPath").and_then(Value::as_str).map(PathBuf::from);
            roots.extend(marketplace_folder(&marketplaces, id, entry).or(cached));
        }
    } else {
        if let Some(cache) = plugins.as_ref().map(|dir| dir.join("cache")) {
            // cache/<marketplace>/<plugin>/<version>
            let mut cached = Vec::new();
            roots_under(&cache, 3, &mut cached);
            roots.extend(cached.into_iter().filter(|root| {
                let mut parts = root.strip_prefix(&cache).into_iter().flatten();
                let (market, plugin) = (parts.next(), parts.next());
                let id = [plugin, market].map(|p| p.unwrap_or_default().to_string_lossy());
                !root.join(".orphaned_at").exists() && !is_off(&id.join("@"))
            }));
        }
        // Inside Claude Code's own folder the neighbours are found with their switches, not here.
        let beside = search.plugin_root.as_ref().and_then(|own| own.parent());
        let known = |dir: &Path| plugins.as_ref().is_some_and(|plugins| is_inside(dir, plugins));
        if let Some(beside) = beside.filter(|dir| !known(dir)) {
            roots_under(beside, 1, &mut roots);
        }
    }
    let mut synced = Vec::new();
    if let Some(account) = plugins.and_then(|dir| latest_account(&dir.join("synced"))) {
        roots_under(&account, 1, &mut synced);
    }
    roots.extend(
        synced.into_iter().filter(|root| !is_off(&format!("{}@synced", plugin_name(root)))),
    );
    roots
}

/// The plugin's folder inside its marketplace, when the marketplace is a folder on this machine.
fn marketplace_folder(marketplaces: &Value, id: &str, entry: &Value) -> Option<PathBuf> {
    let (_, marketplace) = id.rsplit_once('@')?;
    let source = marketplaces.get(marketplace)?.get("source")?;
    if source.get("source")?.as_str()? != "directory" {
        return None;
    }
    let relative = entry.get("entryDeclarations")?.get("relativeSource")?.as_str()?;
    let marketplace = Path::new(source.get("path")?.as_str()?).canonicalize().ok()?;
    let folder = marketplace.join(relative).canonicalize().ok()?;
    (folder.starts_with(&marketplace) && folder.join(".claude-plugin").is_dir()).then_some(folder)
}

/// The account folder in `synced/` that finished syncing last: the one in use.
fn latest_account(synced: &Path) -> Option<PathBuf> {
    child_folders(synced).into_iter().max_by_key(|folder| {
        let modified = |path: &Path| path.metadata().and_then(|m| m.modified()).ok();
        modified(&folder.join(".last-complete-round")).or_else(|| modified(folder))
    })
}

/// The entries of the install list with their `plugin@marketplace` ids. A plugin has one entry per
/// scope; older lists held a single object instead of an array.
fn installs(list: &Value) -> Vec<(&str, &Value)> {
    let Some(plugins) = list.get("plugins").and_then(Value::as_object) else { return Vec::new() };
    plugins
        .iter()
        .flat_map(|(id, entries)| match entries {
            Value::Array(entries) => entries.iter().map(|e| (id.as_str(), e)).collect(),
            entry => vec![(id.as_str(), entry)],
        })
        .collect()
}

/// Which plugins the settings switch on or off. Later files win: the person's, the project's, the
/// person's own for the project, then the organization's.
fn switches(search: &KitSearch, project: Option<&Path>) -> HashMap<String, bool> {
    let mut files = Vec::new();
    if let Some(dir) = &search.config_dir {
        files.push(dir.join("settings.json"));
    }
    if let Some(root) = project {
        files.push(root.join(".claude/settings.json"));
        files.push(root.join(".claude/settings.local.json"));
    }
    if let Some(dir) = &search.config_dir {
        files.push(dir.join("remote-settings.json"));
    }
    if let Some(dir) = &search.managed_dir {
        files.push(dir.join("managed-settings.json"));
        let drop_ins = std::fs::read_dir(dir.join("managed-settings.d"));
        let mut drop_ins: Vec<PathBuf> = drop_ins
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
            .collect();
        drop_ins.sort();
        files.append(&mut drop_ins);
    }
    let mut switches = HashMap::new();
    for settings in files.iter().filter_map(|file| read_json(file)) {
        let Some(plugins) = settings.get("enabledPlugins").and_then(Value::as_object) else {
            continue;
        };
        // A value other than true or false, such as a version range, means on.
        switches.extend(plugins.iter().map(|(id, v)| (id.clone(), v != &Value::Bool(false))));
    }
    switches
}

fn is_inside(path: &Path, folder: &Path) -> bool {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    real(path).starts_with(real(folder))
}

/// The folders directly inside `dir`, in name order, without hidden ones.
fn child_folders(dir: &Path) -> Vec<PathBuf> {
    let mut children: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    children.sort();
    children
}

/// Plugin folders (those with a `.claude-plugin` folder) up to `depth` levels below `dir`.
fn roots_under(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    for child in child_folders(dir) {
        if child.join(".claude-plugin").is_dir() {
            out.push(child);
        } else if depth > 1 {
            roots_under(&child, depth - 1, out);
        }
    }
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn folder_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn plugin_name(root: &Path) -> String {
    read_json(&root.join(".claude-plugin/plugin.json"))
        .and_then(|p| p.get("name")?.as_str().map(|n| n.trim().to_string()))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| folder_name(root))
}

/// The folder of `kit.json` when a kit is named by hand: the folder itself, else `kit/` inside a
/// plugin's folder.
fn kit_folder(path: &Path) -> PathBuf {
    let inner = path.join("kit");
    if !path.join("kit.json").is_file() && inner.join("kit.json").is_file() {
        inner
    } else {
        path.to_path_buf()
    }
}

/// Read and check the kit in `dir`, the folder holding `kit.json`.
pub fn load(dir: &Path, source: KitSource) -> Result<Kit, KitProblem> {
    let in_plugin = dir.file_name().is_some_and(|n| n == "kit");
    let root = if in_plugin { dir.parent().unwrap_or(dir) } else { dir };
    let plugin = plugin_name(root);
    let problem = |id: Option<&Value>, errors: Vec<String>| KitProblem {
        source,
        name: plugin.clone(),
        id: id.and_then(Value::as_str).map(str::to_string),
        errors,
    };
    let Some(json) = read_json(&dir.join("kit.json")) else {
        return Err(problem(None, vec!["kit.json is missing or is not valid JSON.".into()]));
    };
    let Value::Object(mut json) = json else {
        return Err(problem(None, vec!["kit.json must be a JSON object.".into()]));
    };
    // A kit may leave its version out: the plugin's version is the pin.
    if !json.contains_key("version") {
        let version = read_json(&root.join(".claude-plugin/plugin.json"))
            .and_then(|p| Some(p.get("version")?.as_str()?.to_string()));
        json.insert("version".into(), loose_version(version.as_deref()).into());
    }
    check(&json, dir, source, &plugin).map_err(|errors| problem(json.get("id"), errors))
}

/// `1.0` and `v1.2.0` become `1.0.0` and `1.2.0`; anything unreadable is `0.0.0`, so a loose plugin
/// version never hides a kit.
fn loose_version(version: Option<&str>) -> String {
    let version = version.unwrap_or_default().trim().trim_start_matches('v');
    if parse_version(version).is_some() {
        return version.into();
    }
    let (core, pre) = version.split_once('-').map_or((version, None), |(c, p)| (c, Some(p)));
    let parts: Vec<&str> = core.split('.').collect();
    let part = |i: usize| parts.get(i).map_or(Some(0), |p| p.parse::<u64>().ok());
    let full = match (parts.len(), part(0), part(1), part(2)) {
        (1..=3, Some(a), Some(b), Some(c)) => format!("{a}.{b}.{c}"),
        _ => return "0.0.0".into(),
    };
    let full = pre.map_or(full.clone(), |pre| format!("{full}-{pre}"));
    if parse_version(&full).is_some() { full } else { "0.0.0".into() }
}

/// The numbers and pre-release of a semantic version; build metadata after `+` is left out.
fn parse_version(version: &str) -> Option<([u64; 3], Option<&str>)> {
    let words = |s: &str| {
        s.split('.')
            .all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    };
    let (version, build) = version.split_once('+').map_or((version, None), |(v, b)| (v, Some(b)));
    let (core, pre) = version.split_once('-').map_or((version, None), |(c, p)| (c, Some(p)));
    if !build.is_none_or(words) || !pre.is_none_or(words) {
        return None;
    }
    let mut numbers = [0; 3];
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    for (number, part) in numbers.iter_mut().zip(parts) {
        if !part.bytes().all(|b| b.is_ascii_digit()) || (part.len() > 1 && part.starts_with('0')) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    Some((numbers, pre))
}

/// Whether version `a` is newer than `b`, by the rules of semantic versioning: 1.10.0 is newer than
/// 1.9.2, 1.0.0 than 1.0.0-beta, and beta.10 than beta.9.
pub fn newer(a: &str, b: &str) -> bool {
    match (parse_version(a), parse_version(b)) {
        (Some((a, pre_a)), Some((b, pre_b))) => {
            a.cmp(&b).then_with(|| compare_pre_release(pre_a, pre_b)).is_gt()
        }
        (a, b) => a.is_some() && b.is_none(),
    }
}

fn compare_pre_release(a: Option<&str>, b: Option<&str>) -> Ordering {
    let (Some(a), Some(b)) = (a, b) else {
        // No pre-release is the finished version.
        return a.is_none().cmp(&b.is_none());
    };
    let (mut a, mut b) = (a.split('.'), b.split('.'));
    loop {
        let (x, y) = match (a.next(), b.next()) {
            (Some(x), Some(y)) => (x, y),
            (x, y) => return x.is_some().cmp(&y.is_some()),
        };
        let order = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => x.cmp(y),
        };
        if order.is_ne() {
            return order;
        }
    }
}

fn is_id(id: &str) -> bool {
    let word = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    (1..=64).contains(&id.len())
        && id.bytes().all(|b| word(b) || b == b'-')
        && !id.starts_with('-')
        && !id.ends_with('-')
}

/// Check a path from a kit and tidy it (no leading `./`, no trailing `/` on a folder). Paths stay
/// inside the kit folder: no absolute paths, URLs, `..`, backslashes or hidden names.
pub fn check_path(value: &Value, field: &str, extension: Option<&str>) -> Result<String, String> {
    let Some(text) = value.as_str().filter(|v| !v.trim().is_empty()) else {
        return Err(format!("{field} must be a path relative to kit.json."));
    };
    if text.contains('\\') {
        return Err(format!("{field} uses a backslash. Write paths with forward slashes."));
    }
    let scheme = text.split_once(':').is_some_and(|(s, _)| {
        s.starts_with(|c: char| c.is_ascii_alphabetic())
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
    });
    if text.starts_with('/') || scheme {
        return Err(format!(
            "{field} is an absolute path or a URL. Give a path relative to kit.json, such as \"fonts/sans.woff2\"."
        ));
    }
    let mut path = text.strip_prefix("./").unwrap_or(text);
    if extension.is_none() {
        path = path.trim_end_matches('/');
    }
    if path.split('/').any(|s| s == "..") {
        return Err(format!("{field} points outside the kit folder. Keep every file inside it."));
    }
    if path.split('/').any(str::is_empty) {
        return Err(format!("{field} has an empty part. Check for doubled or trailing slashes."));
    }
    if path.split('/').any(|s| s.starts_with('.')) {
        return Err(format!(
            "{field} points at a hidden file or folder. Use a name that does not start with a dot."
        ));
    }
    match extension {
        Some(ext) if !path.to_lowercase().ends_with(ext) => {
            Err(format!("{field} should be a {ext} file."))
        }
        _ => Ok(path.to_string()),
    }
}

fn check(
    json: &Map<String, Value>,
    dir: &Path,
    source: KitSource,
    plugin: &str,
) -> Result<Kit, Vec<String>> {
    let mut errors = Vec::new();
    let text = |key: &str| json.get(key).and_then(Value::as_str).unwrap_or_default();
    match json.get("canvasKit") {
        None => errors.push("canvasKit is missing. Set it to 1.".to_string()),
        Some(v) if v.as_f64() == Some(1.0) => {}
        Some(v) => errors.push(format!(
            "canvasKit {v} is not a format this canvas reads. It reads version 1; updating the canvas plugin may help."
        )),
    }
    if !is_id(text("id")) {
        errors.push("id must be lowercase letters, digits and hyphens, starting and ending with a letter or digit, such as \"acme-brand\".".into());
    }
    let label = text("label").trim();
    if label.is_empty() || text("label").encode_utf16().count() > 80 {
        errors.push("label must be a short name for the kit, up to 80 characters.".into());
    }
    if parse_version(text("version")).is_none() {
        errors.push(
            "version must be a version number such as \"1.2.0\", the same as the plugin version."
                .into(),
        );
    }

    let mut tokens = BTreeMap::new();
    match json.get("tokens") {
        Some(Value::Object(files)) => {
            for (theme, file) in files {
                let field = format!("tokens.{theme}");
                if !["light", "dark", "base"].contains(&theme.as_str()) {
                    errors.push(format!(
                        "{field} is not a token file this canvas knows. Use light, dark or base."
                    ));
                    continue;
                }
                match check_path(file, &field, Some(".json")) {
                    Ok(path) => drop(tokens.insert(theme.clone(), path)),
                    Err(error) => errors.push(error),
                }
            }
        }
        _ => errors.push(
            "tokens must be an object naming the light, dark and base token files (each optional)."
                .into(),
        ),
    }

    let mut fonts = Vec::new();
    match json.get("fonts") {
        None => {}
        Some(Value::Array(faces)) => {
            for (i, face) in faces.iter().enumerate() {
                match check_font(face, &format!("fonts[{i}]")) {
                    Ok(font) => fonts.push(font),
                    Err(mut found) => errors.append(&mut found),
                }
            }
        }
        Some(_) => errors.push("fonts must be a list of font faces.".into()),
    }

    let mut optional = |key: &str, extension| {
        check_path(json.get(key)?, key, extension).map_err(|error| errors.push(error)).ok()
    };
    let logo = optional("logo", Some(".svg"));
    let icons = optional("icons", None);

    let mut canvases = BTreeMap::new();
    match json.get("canvases") {
        None => {}
        Some(Value::Object(folders)) => {
            for (name, folder) in folders {
                let field = format!("canvases.{name}");
                if !is_id(name) {
                    errors.push(format!(
                        "{field} is not a canvas name. Use lowercase names such as doc or deck."
                    ));
                    continue;
                }
                match check_path(folder, &field, None) {
                    Ok(path) => drop(canvases.insert(name.clone(), path)),
                    Err(error) => errors.push(error),
                }
            }
        }
        Some(_) => errors.push(
            "canvases must be an object of folders by canvas name, such as { \"doc\": \"doc\" }."
                .into(),
        ),
    }

    // A slip in a part that only some canvases use costs the kit that part, never its colours and
    // fonts.
    let mut warnings = Vec::new();
    let mut optional = |key: &str, extension| {
        check_path(json.get(key)?, key, extension).map_err(|error| warnings.push(error)).ok()
    };
    let rules = optional("rules", Some(".json"));
    let guide = optional("guide", Some(".md"));
    let description = match json.get("description") {
        None => None,
        Some(Value::String(text)) if text.encode_utf16().count() <= 300 => {
            Some(text.trim().to_string()).filter(|text| !text.is_empty())
        }
        Some(_) => {
            warnings.push(
                "description must be a sentence or two on the look, up to 300 characters.".into(),
            );
            None
        }
    };
    let components = json.get("components").and_then(|components| {
        check_components(components).map_err(|mut found| warnings.append(&mut found)).ok()
    });
    let mut import_map = BTreeMap::new();
    match json.get("importMap") {
        None => {}
        Some(Value::Object(modules)) => {
            for (name, file) in modules {
                let field = format!("importMap.{name}");
                if !is_specifier(name) {
                    warnings.push(format!(
                        "{field} is not a module name. Use lowercase names such as charts or @acme/charts."
                    ));
                    continue;
                }
                if is_page_module(name) {
                    warnings.push(format!("{field} is supplied by the page. Leave it out."));
                    continue;
                }
                if json.get("components").and_then(|c| c.get("import")).and_then(Value::as_str) == Some(name) {
                    warnings.push(format!("{field} is already the name of the kit's components."));
                    continue;
                }
                match check_path(file, &field, Some(".js")) {
                    Ok(path) => drop(import_map.insert(name.clone(), path)),
                    Err(error) => warnings.push(error),
                }
            }
        }
        Some(_) => warnings.push(
            "importMap must be an object of .js files by module name, such as { \"charts\": \"lib/charts.js\" }."
                .into(),
        ),
    }

    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(Kit {
        id: text("id").into(),
        label: label.into(),
        version: text("version").into(),
        source,
        plugin: plugin.into(),
        dir: dir.to_path_buf(),
        tokens,
        fonts,
        logo,
        icons,
        canvases,
        description,
        components,
        import_map,
        rules,
        guide,
        warnings,
    })
}

/// Whether this can be the name of a module in an import: `@kit`, `@acme/motion` or `charts`.
fn is_specifier(name: &str) -> bool {
    let word = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    name.strip_prefix('@').unwrap_or(name).split('/').all(|part| {
        part.bytes().next().is_some_and(word)
            && part.bytes().all(|b| word(b) || b"._-".contains(&b))
    })
}

/// The page supplies these, so that a design and its kit share one copy.
fn is_page_module(name: &str) -> bool {
    matches!(name.split('/').next(), Some("react" | "react-dom"))
}

fn check_components(components: &Value) -> Result<KitComponents, Vec<String>> {
    let Some(components) = components.as_object() else {
        return Err(vec![
            "components must be an object with import, catalog, module and styles.".into(),
        ]);
    };
    let mut errors = Vec::new();
    let import = components.get("import").and_then(Value::as_str).unwrap_or_default();
    if !is_specifier(import) || is_page_module(import) {
        errors.push(
            "components.import must be the name a design imports from, such as \"@kit\".".into(),
        );
    }
    let mut file = |key: &str, extension| {
        let value = components.get(key).unwrap_or(&Value::Null);
        check_path(value, &format!("components.{key}"), Some(extension))
            .map_err(|error| errors.push(error))
            .unwrap_or_default()
    };
    let (catalog, module, styles) =
        (file("catalog", ".json"), file("module", ".js"), file("styles", ".css"));
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(KitComponents { import: import.into(), catalog, module, styles })
}

fn check_font(face: &Value, field: &str) -> Result<KitFont, Vec<String>> {
    let Some(face) = face.as_object() else {
        return Err(vec![format!(
            "{field} must be an object with family, file, weight and style."
        )]);
    };
    let mut errors = Vec::new();
    let family = face.get("family").and_then(Value::as_str).unwrap_or_default();
    // Family names go into CSS and into .xlsx styles, so they keep to plain characters.
    if !(1..=64).contains(&family.chars().count())
        || !family.chars().all(|c| c.is_alphanumeric() || " _.-".contains(c))
    {
        errors.push(format!("{field}.family must be a font name of letters, digits, spaces, dots, hyphens or underscores."));
    }
    let file = check_path(
        face.get("file").unwrap_or(&Value::Null),
        &format!("{field}.file"),
        Some(".woff2"),
    )
    .map_err(|error| errors.push(error));
    let weight = match face.get("weight") {
        Some(Value::Number(n)) => {
            n.as_u64().filter(|n| (1..=1000).contains(n)).map(|n| n.to_string())
        }
        Some(Value::String(range)) => range
            .split_once(' ')
            .and_then(|(from, to)| Some((from.parse::<u16>().ok()?, to.parse::<u16>().ok()?)))
            .filter(|(from, to)| 1 <= *from && from <= to && *to <= 1000)
            .map(|(from, to)| format!("{from} {to}")),
        _ => None,
    };
    if weight.is_none() {
        errors.push(format!("{field}.weight must be a number from 1 to 1000, or a range such as \"100 900\" for a variable font."));
    }
    let style = face.get("style").and_then(Value::as_str);
    if !matches!(style, Some("normal" | "italic")) {
        errors.push(format!("{field}.style must be \"normal\" or \"italic\"."));
    }
    match (file, weight) {
        (Ok(file), Some(weight)) if errors.is_empty() => {
            Ok(KitFont { family: family.into(), file, weight, italic: style == Some("italic") })
        }
        _ => Err(errors),
    }
}

/// The three token files of a theme, merged over the neutral ones every canvas ships with.
#[derive(Clone, Debug)]
pub struct Tokens {
    pub light: Value,
    pub dark: Value,
    pub base: Value,
}

impl Tokens {
    /// The neutral tokens.
    pub fn neutral() -> Self {
        let parse = |text| serde_json::from_str(text).expect("the neutral tokens are valid JSON");
        Self {
            light: parse(include_str!("../../../../tokens/color.light.json")),
            dark: parse(include_str!("../../../../tokens/color.dark.json")),
            base: parse(include_str!("../../../../tokens/base.json")),
        }
    }

    /// The value of a token in one of the three files: `value(&tokens.light, "color.accent")`.
    pub fn value<'a>(group: &'a Value, path: &str) -> Option<&'a Value> {
        path.split('.').try_fold(group, |node, key| node.get(key))?.get("$value")
    }
}

/// Leave out of a token file what is not a group or a token, naming each with its path, so that one
/// slip never replaces a whole group of neutral values.
fn keep_tokens(group: &mut Map<String, Value>, file: &str, path: &str, problems: &mut Vec<String>) {
    group.retain(|key, node| {
        if key.starts_with('$') {
            return true;
        }
        let here = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
        let plain = |v: &Value| v.is_string() || v.is_number();
        match node {
            Value::Object(token) if token.contains_key("$value") => {
                let value = &token["$value"];
                let ok = plain(value) || value.as_array().is_some_and(|v| v.iter().all(plain));
                if !ok {
                    problems.push(format!("{file}: {here} needs a text, number or list value."));
                }
                ok
            }
            Value::Object(group) => {
                keep_tokens(group, file, &here, problems);
                true
            }
            _ => {
                problems
                    .push(format!("{file}: {here} should be a group or a token with a $value."));
                false
            }
        }
    });
}

/// Merge a token file over the neutral one by path, as `mergeTokens` in `src/kit/tokens.ts` does: a
/// token replaces the token at its path whole, and groups merge key by key. A group where the
/// neutral file has a token, or the reverse, is a slip: it is named and left out.
fn merge(
    base: &mut Map<String, Value>,
    over: Map<String, Value>,
    file: &str,
    path: &str,
    problems: &mut Vec<String>,
) {
    let is_token = |v: &Value| v.get("$value").is_some();
    for (key, node) in over {
        let here = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
        match base.get_mut(&key) {
            Some(old) if !key.starts_with('$') => {
                if is_token(old) != is_token(&node) {
                    let kind = if is_token(old) { "a token with a $value" } else { "a group" };
                    problems.push(format!("{file}: {here} should be {kind}."));
                } else if is_token(&node) {
                    *old = node;
                } else if let (Value::Object(old), Value::Object(node)) = (old, node) {
                    merge(old, node, file, &here, problems);
                }
            }
            _ => drop(base.insert(key, node)),
        }
    }
}

impl Kit {
    /// The path of one of the kit's files, or `None` when it is not there or leads outside the kit.
    pub fn file(&self, path: &str) -> Option<PathBuf> {
        let path = check_path(&Value::String(path.into()), "file", None).ok()?;
        let dir = self.dir.canonicalize().ok()?;
        let real = dir.join(path).canonicalize().ok()?;
        (real.starts_with(&dir) && real.is_file()).then_some(real)
    }

    /// The kit's tokens over the neutral ones, and a sentence for each token or file that could not
    /// be read (the neutral values stand in for it).
    pub fn read_tokens(&self) -> (Tokens, Vec<String>) {
        let mut tokens = Tokens::neutral();
        let mut problems = Vec::new();
        for (theme, path) in &self.tokens {
            let slot = match theme.as_str() {
                "light" => &mut tokens.light,
                "dark" => &mut tokens.dark,
                _ => &mut tokens.base,
            };
            match self.file(path).and_then(|file| read_json(&file)) {
                Some(Value::Object(mut json)) => {
                    keep_tokens(&mut json, path, "", &mut problems);
                    if let Value::Object(slot) = slot {
                        merge(slot, json, path, "", &mut problems);
                    }
                }
                _ => problems.push(format!("{path} is missing or is not a JSON object.")),
            }
        }
        (tokens, problems)
    }
}
