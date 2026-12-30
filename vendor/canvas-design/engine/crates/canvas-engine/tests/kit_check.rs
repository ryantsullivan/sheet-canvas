//! The kit checker, the contrast report and the stylesheet of a kit.

use std::fs;
use std::path::{Path, PathBuf};

use canvas_engine::kits::{CONTRAST_PAIRS, KitCheck, Tokens, check_kit, is_plain_svg};
use serde_json::{Value, json};

mod support;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Folder {
    /// A kit plugin that uses every part of the format and has nothing wrong with it.
    fn new() -> Self {
        let folder = Self(support::temp_dir("kit-check"));
        folder.json(".claude-plugin/plugin.json", json!({"name": "acme", "version": "1.2.0"}));
        folder.json(
            "kit/kit.json",
            json!({
                "canvasKit": 1, "id": "acme", "label": "Acme", "version": "1.2.0",
                "tokens": {"light": "light.json", "dark": "dark.json", "base": "base.json"},
                "fonts": [{"family": "Acme Sans", "file": "fonts/a.woff2", "weight": 400, "style": "normal"}],
                "logo": "logo.svg", "icons": "icons", "canvases": {"doc": "doc"},
                "components": {"import": "@kit", "catalog": "catalog.json", "module": "dist/kit.js", "styles": "dist/kit.css"},
                "rules": "rules.json", "guide": "guide.md"
            }),
        );
        let accent = |value: &str| json!({"color": {"accent": {"$value": value}}});
        folder.json("kit/light.json", accent("#0b5d4b"));
        folder.json("kit/dark.json", accent("oklch(0.8 0.1 170)"));
        folder.json(
            "kit/base.json",
            json!({"font": {"sans": {"$value": ["Acme Sans", "system-ui"]}}}),
        );
        folder.json(
            "kit/catalog.json",
            json!({"components": [{"name": "Button", "description": "Does it.", "example": "button.tsx"}]}),
        );
        folder.json("kit/rules.json", json!({"version": 1}));
        for (file, text) in [
            ("fonts/a.woff2", "wOF2…"),
            ("fonts/LICENSE.txt", "Open"),
            ("logo.svg", "<svg><path fill=\"url(#a)\"/></svg>"),
            ("icons/plus.svg", "<svg/>"),
            ("doc/page.json", "{}"),
            ("dist/kit.js", ""),
            ("dist/kit.css", ""),
            ("button.tsx", ""),
            ("guide.md", "# Acme"),
        ] {
            folder.write(&format!("kit/{file}"), text);
        }
        folder
    }

    fn write(&self, path: &str, text: &str) {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn json(&self, path: &str, value: Value) {
        self.write(path, &value.to_string());
    }

    fn remove(&self, path: &str) {
        let path = self.0.join(path);
        if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }.unwrap();
    }

    fn check(&self) -> KitCheck {
        check_kit(&self.0).1
    }
}

#[test]
fn a_whole_kit_passes_from_either_folder() {
    let kit = Folder::new();
    assert_eq!(kit.check(), KitCheck::default());
    assert_eq!(check_kit(&kit.0.join("kit")).0.unwrap().id, "acme");
}

#[test]
fn every_missing_file_is_named() {
    let kit = Folder::new();
    for path in [
        "light.json",
        "fonts/a.woff2",
        "logo.svg",
        "icons",
        "doc",
        "dist",
        "button.tsx",
        "rules.json",
        "guide.md",
    ] {
        kit.remove(&format!("kit/{path}"));
    }
    let check = kit.check();
    assert!(!check.ok());
    assert_eq!(
        check.errors,
        [
            "light.json is missing or is not a JSON object.",
            "The font file fonts/a.woff2 is missing.",
            "logo.svg is missing.",
            "The folder icons, named in icons, is missing.",
            "dist/kit.js is missing. Build the kit's components first.",
            "dist/kit.css is missing. Build the kit's components first.",
            "catalog.json: the example of Button, button.tsx, is missing.",
            "rules.json, named in rules, is missing.",
            "guide.md, named in guide, is missing.",
            "The folder doc, named in canvases.doc, is missing.",
        ]
    );
}

#[test]
fn what_is_in_the_files_is_checked() {
    let kit = Folder::new();
    kit.json(".claude-plugin/plugin.json", json!({"name": "acme", "version": "2.0.0"}));
    kit.json(
        "kit/light.json",
        json!({"color": {"accent": {"$value": "#9ad"}, "text": {"$value": "ink"}, "border": {"$value": "red;}"}}}),
    );
    kit.remove("kit/dark.json");
    kit.json("kit/dark.json", json!({}));
    kit.json(
        "kit/base.json",
        json!({"font": {"serif": {"$value": "'Acme Serif', serif"}, "mono": {"$value": ["ui-monospace"]}}, "a}b": {"$value": 1}, "space": {"1.5": {"$value": "6px"}}, "open": {"$value": "rgb(0"}, "set": {"$value": "image-set('https://a.example/x' 1x)"}}),
    );
    kit.write("kit/fonts/a.woff2", "OTTO…");
    kit.remove("kit/fonts/LICENSE.txt");
    kit.write("kit/icons/plus.svg", "<svg onload=\"x()\"/>");
    kit.write("kit/rules.json", "[]");
    kit.json(
        "kit/catalog.json",
        json!({"components": [{"name": "Card"}, {"name": "Card", "description": "One."}, {}]}),
    );
    let check = kit.check();
    assert_eq!(
        check.errors,
        [
            "base.json: \"a}b\" cannot be the name of a CSS variable. Use letters, digits, hyphens and underscores.",
            "base.json: open has a value that cannot be used in CSS. Leave out braces, semicolons, comments, url(), image-set(), src() and @import, and close every quote and bracket.",
            "base.json: set has a value that cannot be used in CSS. Leave out braces, semicolons, comments, url(), image-set(), src() and @import, and close every quote and bracket.",
            "base.json: \"space.1.5\" cannot be the name of a CSS variable. Use letters, digits, hyphens and underscores.",
            "light.json: color.border has a value that cannot be used in CSS. Leave out braces, semicolons, comments, url(), image-set(), src() and @import, and close every quote and bracket.",
            "fonts/a.woff2 is not a WOFF2 font.",
            "icons/plus.svg is not a plain drawing. Use an SVG without scripts, links or other files in it.",
            "catalog.json lists Card twice.",
            "catalog.json has a component without a name.",
            "rules.json is not a JSON object.",
        ]
    );
    assert_eq!(
        check.warnings,
        [
            "kit.json says version 1.2.0 and the plugin says 2.0.0. Keep the two equal.",
            "light.json: color.text is `ink`, whose contrast cannot be checked. Write it as hex, such as \"#0b5d4b\".",
            "The kit has colours for the light theme only, so the dark theme keeps the neutral look.",
            "In the light theme, accent on surface reaches 2.29:1; it needs 4.5:1.",
            "In the light theme, accent-text on accent reaches 2.29:1; it needs 4.5:1.",
            "There is no licence beside the fonts in fonts. Add each font's licence file, and only ship fonts whose licence allows it.",
            "font.serif starts with Acme Serif, which the kit does not bundle. Where it is not installed, text falls back to the next font.",
            "catalog.json: Card has no description, so nobody can tell what it is for.",
        ]
    );
    // A part that is left out for a slip was meant to be there.
    kit.json(
        "kit/kit.json",
        json!({"canvasKit": 1, "id": "a", "label": "A", "version": "2.0.0", "tokens": {}, "guide": "a.txt"}),
    );
    assert_eq!(kit.check().errors, ["guide should be a .md file."]);
    kit.write("kit/kit.json", "{}");
    assert!(!kit.check().ok());
}

#[test]
fn a_drawing_with_anything_but_a_drawing_in_it_is_found() {
    for svg in [
        "<svg viewBox=\"0 0 1 1\"><use href=\"#a\"/><path style=\"fill:url('#b')\"/></svg>",
        "<svg xmlns:xlink='http://www.w3.org/1999/xlink'><title>Turn on = go</title><image xlink:href = \"data:image/png;base64,aa\"/></svg>",
        "<?xml version='1.0'?><!DOCTYPE svg><svg xmlns='http://www.w3.org/2000/svg' xmlns:e='https://e.example'><e:view/><style>a{fill:url(#b)}</style></svg>",
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><svg><text>50% &amp; up</text></svg>",
        "<?xml version='1.0' encoding='iso-8859-1'?><svg/>",
        "<!DOCTYPE svg PUBLIC '-//W3C//DTD SVG 1.1//EN' 'http://www.w3.org/x.dtd'><!-- [50%] & up --><svg/>",
        "<!DOCTYPE svg [<!ENTITY ink '#123'>]><svg><path fill='&ink;'/></svg>",
    ] {
        assert!(is_plain_svg(svg), "{svg}");
    }
    for svg in [
        "<p>no</p>",
        "<svg><script>1</script></svg>",
        "<svg onload='x()'/>",
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:s='http://www.w3.org/2000/svg'><s:script>1</s:script></svg>",
        "<svg xmlns:h='http://www.w3.org/1999/xhtml'><h:p>1</h:p></svg>",
        "<svg><image src='https://a.example/x'/></svg>",
        "<svg><path style='fill:u\\72l(https://a.example)'/></svg>",
        "<svg",
        "<svg><a href='https://a.example'/></svg>",
        "<svg><path fill=\"url(https://a.example/x)\"/></svg>",
        "<svg><style>@import 'a.css'</style></svg>",
        "<svg><style>@im<!-- -->port 'a.css'</style></svg>",
        "<svg><style>a{fill:u<g/>rl(https://a.example)}</style></svg>",
        "<svg><style>a{mask:image-set('https://a.example/x' 1x)}</style></svg>",
        "<svg><path style=\"mask:-webkit-image-set('a.png' 1x)\"/></svg>",
        "<?xml-stylesheet href='https://a.example/a.css'?><svg/>",
        "<!DOCTYPE svg [<!ENTITY a \"&#60;script>1&#60;/script>\">]><svg>&a;</svg>",
        "<!DOCTYPE svg [<!NOTATION n SYSTEM '><!-- '>]><svg/>",
        "<?xml version='1.0' encoding='Shift_JIS'?><svg/>",
        "<!DOCTYPE svg [<!ENTITY a SYSTEM 'x'><!ENTITY a 'z'>]><svg><style>@imp&a;ort 'a'</style></svg>",
        "<!-- <!DOCTYPE x> --><!DOCTYPE svg [<!ATTLIST svg onload CDATA 'x()'>]><svg/>",
        "<!DOCTYPE svg [<!ATTLIST svg onload CDATA 'x()'>]><svg/>",
        "<!DOCTYPE svg [<!ENTITY % a \"&#60;!ATTLIST svg onload CDATA 'x()'>\"> %a;]><svg/>",
    ] {
        assert!(!is_plain_svg(svg), "{svg}");
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../test/fixtures/kit")
}

/// The lines of a stylesheet in each rule, whatever their order, without comments.
fn rules(css: &str) -> Vec<Vec<String>> {
    let mut rules: Vec<Vec<String>> = css
        .split('}')
        .map(|rule| {
            let lines = rule.lines().map(str::trim);
            let mut lines: Vec<String> = lines
                .filter(|line| !line.is_empty() && !line.starts_with("/*"))
                .map(String::from)
                .collect();
            lines.sort();
            lines
        })
        .filter(|lines| !lines.is_empty())
        .collect();
    rules.sort();
    rules
}

/// `test/kit.test.ts` writes these two files, so the engine and the TypeScript module agree.
#[test]
fn the_stylesheet_and_the_contrast_report_are_those_of_the_typescript_module() {
    let (kit, _) = check_kit(&fixtures());
    let kit = kit.unwrap();
    let (tokens, _) = kit.read_tokens();
    let expected = fs::read_to_string(fixtures().join("expected.css")).unwrap();
    assert_eq!(rules(&kit.stylesheet(&tokens, |path| format!("/kit/{path}"))), rules(&expected));

    let expected: Value =
        serde_json::from_slice(&fs::read(fixtures().join("expected-contrast.json")).unwrap())
            .unwrap();
    let pairs: Vec<Value> = CONTRAST_PAIRS
        .iter()
        .map(|(f, b, m)| json!({"foreground": f, "background": b, "minimum": m}))
        .collect();
    let same =
        |a: &Value, b: &Value| a.to_string().replace(".0", "") == b.to_string().replace(".0", "");
    assert!(same(&json!(pairs), &expected["pairs"]));
    // The dark colours on the light theme's surfaces, so that there is something to report.
    let mut bad = Tokens::neutral();
    bad.light["color"]["accent"] = tokens.dark["color"]["accent"].clone();
    bad.light["color"]["text"] = json!({"$value": "ink"});
    let found = json!(bad.contrast_failures(CONTRAST_PAIRS));
    assert!(same(&found, &expected["failures"]), "{found}\n{}", expected["failures"]);
}
