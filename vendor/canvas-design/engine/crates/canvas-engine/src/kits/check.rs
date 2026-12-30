//! The kit checker: everything a kit promises in its `kit.json`, looked at on disk. A canvas offers a
//! kit whenever [`load`] can read it; this says what would still go wrong with it, for whoever makes
//! the kit. `<engine> --check-kit <folder>` runs it from a terminal or CI.

use std::path::Path;

use serde::Serialize;
use serde_json::{Map, Value};

use super::look::{CONTRAST_PAIRS, css_value, is_safe_css, is_safe_name};
use resvg::usvg::roxmltree;

use super::{Kit, KitSource, load, read_json};
use crate::color::Color;

/// What the checker found, as plain sentences.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct KitCheck {
    /// What stops the kit, or a part of it, from working.
    pub errors: Vec<String>,
    /// What works but is likely not meant, such as text that is hard to read.
    pub warnings: Vec<String>,
}

impl KitCheck {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

/// Font names that need no file: the generic ones, and those every canvas ships.
const KNOWN_FONTS: [&str; 16] = [
    "serif",
    "sans-serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
    "ui-serif",
    "ui-sans-serif",
    "ui-monospace",
    "ui-rounded",
    "inherit",
    "-apple-system",
    "BlinkMacSystemFont",
    "Inter Variable",
    "Source Serif 4 Variable",
    "JetBrains Mono Variable",
];

/// Check the kit in `dir`: the folder that holds `kit.json`, or a kit plugin's folder.
pub fn check_kit(dir: &Path) -> (Option<Kit>, KitCheck) {
    match load(&super::kit_folder(dir), KitSource::Local) {
        Ok(kit) => {
            let check = kit.check();
            (Some(kit), check)
        }
        Err(problem) => (None, KitCheck { errors: problem.errors, ..Default::default() }),
    }
}

impl Kit {
    /// Look at every file the kit names and at what its tokens say. A part that [`load`] left out is
    /// an error here, since its maker meant it to be there.
    pub fn check(&self) -> KitCheck {
        let mut check = KitCheck { errors: self.warnings.clone(), ..Default::default() };
        self.check_version(&mut check);
        self.check_tokens(&mut check);
        self.check_fonts(&mut check);
        self.check_drawings(&mut check);
        self.check_components(&mut check);
        for (field, path) in [("rules", &self.rules), ("guide", &self.guide)] {
            let Some(path) = path else { continue };
            match self.file(path) {
                None => check.errors.push(format!("{path}, named in {field}, is missing.")),
                Some(file)
                    if field == "rules" && !read_json(&file).is_some_and(|v| v.is_object()) =>
                {
                    check.errors.push(format!("{path} is not a JSON object."));
                }
                Some(_) => {}
            }
        }
        for (canvas, path) in &self.canvases {
            if !self.folder(path) {
                check
                    .errors
                    .push(format!("The folder {path}, named in canvases.{canvas}, is missing."));
            }
        }
        check
    }

    /// Whether a folder of the kit is there and really inside it.
    fn folder(&self, path: &str) -> bool {
        let real = |path: &Path| path.canonicalize().ok();
        real(&self.dir)
            .zip(real(&self.dir.join(path)))
            .is_some_and(|(kit, folder)| folder.starts_with(kit) && folder.is_dir())
    }

    fn check_version(&self, check: &mut KitCheck) {
        let plugin = self.dir.parent().filter(|_| self.dir.ends_with("kit"));
        let version = plugin
            .and_then(|root| read_json(&root.join(".claude-plugin/plugin.json")))
            .and_then(|p| Some(p.get("version")?.as_str()?.to_string()));
        if let Some(version) = version.filter(|v| *v != self.version) {
            check.warnings.push(format!(
                "kit.json says version {} and the plugin says {version}. Keep the two equal.",
                self.version
            ));
        }
    }

    fn check_tokens(&self, check: &mut KitCheck) {
        let (tokens, problems) = self.read_tokens();
        check.errors.extend(problems);
        let mut themes = [false; 2];
        for (theme, path) in &self.tokens {
            let Some(json) = self.file(path).and_then(|file| read_json(&file)) else { continue };
            walk(&json, "", true, &mut |name, safe, value| {
                let css = css_value(value);
                if !safe {
                    check.errors.push(format!(
                        "{path}: {name:?} cannot be the name of a CSS variable. Use letters, digits, hyphens and underscores."
                    ));
                } else if !is_safe_css(&css) {
                    check.errors.push(format!(
                        "{path}: {name} has a value that cannot be used in CSS. Leave out braces, semicolons, comments, url(), image-set(), src() and @import, and close every quote and bracket."
                    ));
                } else if name.starts_with("color.") {
                    if Color::parse(&css).is_none() {
                        check.warnings.push(format!(
                            "{path}: {name} is `{css}`, whose contrast cannot be checked. Write it as hex, such as \"#0b5d4b\"."
                        ));
                    }
                    match theme.as_str() {
                        "light" => themes[0] = true,
                        "dark" => themes[1] = true,
                        _ => {}
                    }
                }
            });
        }
        if themes[0] != themes[1] {
            let (has, lacks) = if themes[0] { ("light", "dark") } else { ("dark", "light") };
            check.warnings.push(format!(
                "The kit has colours for the {has} theme only, so the {lacks} theme keeps the neutral look."
            ));
        }
        // A colour that cannot be read is named above already.
        let failures = tokens.contrast_failures(CONTRAST_PAIRS);
        check
            .warnings
            .extend(failures.into_iter().filter(|f| f.ratio.is_some()).map(|f| f.message));
    }

    fn check_fonts(&self, check: &mut KitCheck) {
        let mut folders = Vec::new();
        for font in &self.fonts {
            let Some(file) = self.file(&font.file) else {
                check.errors.push(format!("The font file {} is missing.", font.file));
                continue;
            };
            let head = std::fs::File::open(&file).and_then(|mut file| {
                let mut head = [0; 4];
                std::io::Read::read_exact(&mut file, &mut head).map(|()| head)
            });
            if !head.is_ok_and(|head| &head == b"wOF2") {
                check.errors.push(format!("{} is not a WOFF2 font.", font.file));
            }
            let folder = font.file.rsplit_once('/').map_or("", |(folder, _)| folder);
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        for folder in folders {
            let names = std::fs::read_dir(self.dir.join(folder)).into_iter().flatten().flatten();
            let is_licence = |name: String| {
                let name = name.to_lowercase();
                name.contains("licen") || name.contains("ofl")
            };
            if !names.into_iter().any(|e| is_licence(e.file_name().to_string_lossy().into())) {
                check.warnings.push(format!(
                    "There is no licence beside the fonts in {}. Add each font's licence file, and only ship fonts whose licence allows it.",
                    if folder.is_empty() { "the kit" } else { folder }
                ));
            }
        }
        // Only what the kit says itself; the neutral stacks are the canvas's own.
        let base = self.tokens.get("base").and_then(|path| read_json(&self.file(path)?));
        for (role, token) in base.iter().filter_map(|b| b.get("font")?.as_object()).flatten() {
            let first = match token.get("$value") {
                Some(Value::Array(names)) => names.first().and_then(Value::as_str),
                Some(Value::String(stack)) => stack.split(',').next(),
                _ => None,
            };
            let first = first.map(|name| name.trim().trim_matches(['"', '\'']));
            let Some(first) = first.filter(|name| !KNOWN_FONTS.contains(name)) else { continue };
            if !self.fonts.iter().any(|font| font.family.eq_ignore_ascii_case(first)) {
                check.warnings.push(format!(
                    "font.{role} starts with {first}, which the kit does not bundle. Where it is not installed, text falls back to the next font."
                ));
            }
        }
    }

    fn check_drawings(&self, check: &mut KitCheck) {
        let mut drawing = |path: &str| {
            match self.file(path).map(std::fs::read_to_string) {
            None => check.errors.push(format!("{path} is missing.")),
            Some(Ok(svg)) if is_plain_svg(&svg) => {}
            Some(_) => check.errors.push(format!(
                "{path} is not a plain drawing. Use an SVG without scripts, links or other files in it."
            )),
        }
        };
        if let Some(logo) = &self.logo {
            drawing(logo);
        }
        let Some(icons) = &self.icons else { return };
        if !self.folder(icons) {
            check.errors.push(format!("The folder {icons}, named in icons, is missing."));
            return;
        }
        let mut names: Vec<String> = std::fs::read_dir(self.dir.join(icons))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".svg") && !name.starts_with('.'))
            .collect();
        names.sort();
        for name in names {
            drawing(&format!("{icons}/{name}"));
        }
    }

    fn check_components(&self, check: &mut KitCheck) {
        let modules = self.import_map.values().map(String::as_str);
        let built = self.components.iter().flat_map(|c| [c.module.as_str(), c.styles.as_str()]);
        for path in modules.chain(built) {
            if self.file(path).is_none() {
                check.errors.push(format!("{path} is missing. Build the kit's components first."));
            }
        }
        let Some(components) = &self.components else { return };
        let path = &components.catalog;
        let catalog = self.file(path).and_then(|file| read_json(&file));
        let Some(list) = catalog.as_ref().and_then(|c| c.get("components")?.as_array()) else {
            check.errors.push(format!("{path} must be a JSON object with a list of components."));
            return;
        };
        let mut names = std::collections::HashSet::new();
        for component in list {
            let text = |key: &str| component.get(key).and_then(Value::as_str);
            let Some(name) = text("name").filter(|name| !name.is_empty()) else {
                check.errors.push(format!("{path} has a component without a name."));
                continue;
            };
            if !names.insert(name) {
                check.errors.push(format!("{path} lists {name} twice."));
            }
            if text("description").is_none_or(|text| text.trim().is_empty()) {
                check.warnings.push(format!(
                    "{path}: {name} has no description, so nobody can tell what it is for."
                ));
            }
            if let Some(example) = text("example").filter(|example| self.file(example).is_none()) {
                check.errors.push(format!("{path}: the example of {name}, {example}, is missing."));
            }
        }
    }
}

/// Every token of a file with its path, and whether every key on that path can be in a CSS variable's
/// name. The path alone cannot say, as a key may have a dot in it.
fn walk(group: &Value, path: &str, safe: bool, each: &mut impl FnMut(&str, bool, &Value)) {
    let none = Map::new();
    for (key, node) in group.as_object().unwrap_or(&none) {
        if key.starts_with('$') {
            continue;
        }
        let here = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
        let safe = safe && is_safe_name(key);
        match node.get("$value") {
            Some(value) => each(&here, safe, value),
            None => walk(node, &here, safe, each),
        }
    }
}

/// What a drawing is made of. Scripts, links, animations and embedded pages are not on the list.
const SVG_ELEMENTS: &str = " svg g defs symbol use path rect circle ellipse line polyline polygon text \
    tspan textPath title desc metadata style linearGradient radialGradient stop clipPath mask pattern \
    marker filter image switch view ";

/// Whether an SVG only draws: no scripts, no handlers, and nothing loaded from elsewhere.
pub fn is_plain_svg(svg: &str) -> bool {
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let Ok(document) = roxmltree::Document::parse_with_options(svg, options) else { return false };
    let known = |name: &str| {
        name.starts_with("fe") || SVG_ELEMENTS.split_whitespace().any(|known| known == name)
    };
    // A browser follows more of a document type than the parser here, so one may only name plain
    // entities: no attributes for elements, and no entity from elsewhere or put together from others.
    let before = &svg[..document.root_element().range().start];
    let declares = ["<!ATTLIST", "<!ELEMENT", "<!NOTATION"].iter().any(|it| before.contains(it))
        || !before.split("<!ENTITY").skip(1).all(is_plain_entity);
    // A stylesheet can also be named before the drawing starts.
    let linked = |node: roxmltree::Node| node.pi().is_some_and(|pi| pi.target == "xml-stylesheet");
    document.root_element().tag_name().name() == "svg"
        && !declares
        && is_read_as_text(before)
        && !document.descendants().any(linked)
        && document.descendants().filter(|node| node.is_element()).all(|node| {
            let tag = node.tag_name();
            let drawn = match tag.namespace() {
                None | Some("http://www.w3.org/2000/svg") => known(tag.name()),
                Some("http://www.w3.org/1999/xhtml") => false,
                // An editor's own notes, which a browser passes over.
                Some(_) => true,
            };
            // A browser reads the text of a style as one, also around a comment or an element.
            let css = || node.children().filter(|n| n.is_text()).filter_map(|n| n.text());
            let styles = tag.name() != "style" || loads_nothing(&css().collect::<String>());
            drawn
                && styles
                && node.attributes().all(|attribute| {
                    let value = attribute.value().trim();
                    match attribute.name().to_ascii_lowercase().as_str() {
                        // A link may point inside the drawing, or hold a picture itself.
                        "href" | "src" => {
                            value.starts_with('#') || value.starts_with("data:image/")
                        }
                        name => !name.starts_with("on") && loads_nothing(value),
                    }
                })
        })
}

/// Whether the declaration that starts with `entity`, after its keyword, gives a name a value that
/// refers to nothing else.
fn is_plain_entity(entity: &str) -> bool {
    let value = entity.trim_start().split_once(char::is_whitespace).map(|(_, value)| value.trim());
    let Some((value, quote)) = value.and_then(|value| {
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        Some((&value[1..], quote))
    }) else {
        return false;
    };
    value.split_once(quote).is_some_and(|(value, _)| !value.contains(['&', '%']))
}

/// Whether a browser reads the same text as the check does, by the encoding the file names. In some
/// others, a letter can swallow the character after it.
fn is_read_as_text(before: &str) -> bool {
    let start = before.trim_start_matches('\u{feff}');
    let Some(line) = start.strip_prefix("<?xml").and_then(|rest| rest.split("?>").next()) else {
        return true;
    };
    line.split_once("encoding").is_none_or(|(_, rest)| {
        let name = rest.trim_start_matches(|c: char| c.is_whitespace() || "='\"".contains(c));
        let name = name.split(['"', '\'']).next().unwrap_or_default();
        ["utf-8", "us-ascii", "iso-8859-1"].iter().any(|known| name.eq_ignore_ascii_case(known))
    })
}

/// Whether what CSS names with `url()` is all inside the drawing. `image-set()` and `src()` also take
/// an address without `url()`, and no plain drawing needs them.
fn loads_nothing(css: &str) -> bool {
    let css = css.to_lowercase();
    // A backslash can spell any of these another way.
    !css.contains('\\')
        && !["@import", "image-set(", "src("].iter().any(|load| css.contains(load))
        && css.split("url(").skip(1).all(|rest| {
            let target = rest.trim_start().trim_start_matches(['"', '\'']);
            target.starts_with('#') || target.starts_with("data:")
        })
}
