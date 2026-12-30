//! The kits a workbook can use: the neutral one, and those the shared engine finds among the
//! installed plugins or at `SHEET_CANVAS_KIT_PATH`.

use std::path::PathBuf;

use canvas_engine::kits::{self, KitProblem, KitSearch, KitSource as Found, Tokens};
use serde_json::{Value, json};
use sheet_kit::{KitSource, SheetKit, neutral_reviewer};

/// Where a kit comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// It ships with sheet-canvas.
    BuiltIn,
    /// An installed kit plugin.
    Plugin,
    /// The folder named by the kit path setting.
    Local,
}

/// A kit with its files read.
#[derive(Clone, Debug)]
pub struct Kit {
    pub sheet: SheetKit,
    pub origin: Origin,
    /// The kit's sheet add-on folder, when it has one.
    pub addon: Option<PathBuf>,
    /// The checklist the model-auditor agent follows.
    pub reviewer: String,
}

/// Every kit, the neutral one first, and the ones that cannot be used.
pub struct Kits {
    pub kits: Vec<Kit>,
    pub problems: Vec<KitProblem>,
}

fn neutral() -> Kit {
    Kit {
        sheet: SheetKit::neutral(),
        origin: Origin::BuiltIn,
        addon: None,
        reviewer: neutral_reviewer().to_string(),
    }
}

/// The first family of a font token, when the kit sets one of its own.
fn sans(tokens: &Tokens) -> Option<String> {
    let first = |tokens: &Tokens| match Tokens::value(&tokens.base, "font.sans")? {
        Value::Array(families) => families.first()?.as_str().map(str::to_string),
        Value::String(families) => {
            let family = families.split(',').next()?.trim();
            Some(family.trim_matches(['"', '\'']).to_string())
        }
        _ => None,
    };
    first(tokens).filter(|family| first(&Tokens::neutral()).as_ref() != Some(family))
}

fn read(kit: &kits::Kit) -> Kit {
    let (tokens, mut problems) = kit.read_tokens();
    let folder = kit.canvases.get("sheet");
    let text = |path: &str| {
        kit.file(&format!("{}/{path}", folder?)).and_then(|file| std::fs::read_to_string(file).ok())
    };
    let addon = text("sheet.json");
    if let (Some(folder), None) = (folder, &addon) {
        problems.push(format!("{folder}/sheet.json is missing or cannot be read."));
    }
    let mut sheet = SheetKit::load(&KitSource {
        id: &kit.id,
        label: &kit.label,
        version: &kit.version,
        light: &tokens.light,
        dark: &tokens.dark,
        sans: sans(&tokens).as_deref(),
        addon: addon.as_deref(),
    });
    let own = sheet.reviewer.as_deref().and_then(|path| {
        let found = text(path);
        if found.is_none() {
            problems.push(format!(
                "{path} is missing or cannot be read, so the neutral checklist is used."
            ));
        }
        found
    });
    problems.append(&mut sheet.notes);
    sheet.notes = problems;
    Kit {
        origin: match kit.source {
            Found::Plugin => Origin::Plugin,
            Found::Local => Origin::Local,
        },
        addon: addon.and(folder).map(|folder| kit.dir.join(folder)),
        reviewer: own.unwrap_or_else(|| neutral_reviewer().to_string()),
        sheet,
    }
}

impl Kits {
    /// Reads the disk each time, so a kit being designed shows its changes on the next call.
    pub fn find(search: &KitSearch) -> Self {
        let found = kits::discover(search);
        let neutral = neutral();
        // The neutral kit's id is what workbooks without a kit use, so no plugin can take it.
        let (taken, others): (Vec<_>, Vec<_>) =
            found.kits.iter().partition(|kit| kit.id == neutral.sheet.id);
        let mut problems = found.problems;
        problems.extend(taken.into_iter().map(|kit| KitProblem {
            source: kit.source,
            name: kit.plugin.clone(),
            id: Some(kit.id.clone()),
            errors: vec![format!(
                "The id {} belongs to the kit that ships with sheet-canvas.",
                kit.id
            )],
        }));
        let kits = std::iter::once(neutral).chain(others.into_iter().map(read)).collect();
        Self { kits, problems }
    }

    /// The kit for a workbook, from the `kit` in its `workbook.json`, and a sentence when it is not
    /// the one the workbook was built with. A kit that is not installed gives the neutral look and
    /// leaves the workbook's own setting alone.
    pub fn for_workbook(&self, id: Option<&str>, version: Option<&str>) -> (&Kit, Option<String>) {
        let neutral = &self.kits[0];
        let Some(id) = id else { return (neutral, None) };
        let Some(kit) = self.kits.iter().find(|kit| kit.sheet.id == id) else {
            return (
                neutral,
                Some(format!(
                    "This workbook uses the kit {id}, which is not installed here, so it is shown with the neutral one."
                )),
            );
        };
        let (label, installed) = (&kit.sheet.label, &kit.sheet.version);
        let note = version.filter(|built| built != installed).map(|built| {
            let age = if kits::newer(installed, built) { "an older" } else { "a newer" };
            format!("This workbook was built with {age} version of {label}: {built}, and {installed} is installed.")
        });
        (kit, note)
    }

    /// What `list_kits` answers.
    pub fn describe(&self) -> Value {
        let kits: Vec<Value> = self
            .kits
            .iter()
            .map(|kit| {
                let mut out = json!({
                    "id": kit.sheet.id,
                    "label": kit.sheet.label,
                    "version": kit.sheet.version,
                    "from": match kit.origin {
                        Origin::BuiltIn => "sheet-canvas",
                        Origin::Plugin => "plugin",
                        Origin::Local => "path",
                    },
                });
                if !kit.sheet.notes.is_empty() {
                    out["notes"] = json!(kit.sheet.notes);
                }
                out
            })
            .collect();
        let mut out = json!({ "kits": kits });
        if !self.problems.is_empty() {
            let problems = self.problems.iter();
            out["problems"] =
                problems.map(|p| json!({ "name": p.name, "errors": p.errors })).collect();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A kit plugin installed the way Claude Code does it, with `kit.json` fields after the usual ones.
    fn install(config: &Path, id: &str, fields: &str) -> PathBuf {
        let root = config.join("plugins/synced/account").join(id);
        write(root.join(".claude-plugin/plugin.json"), &format!(r#"{{"name":"{id}"}}"#));
        write(
            root.join("kit/kit.json"),
            &format!(r#"{{"canvasKit":1,"id":"{id}","label":"Acme","version":"1.2.0",{fields}}}"#),
        );
        root.join("kit")
    }

    fn find(config: &Path) -> Kits {
        Kits::find(&KitSearch { config_dir: Some(config.to_path_buf()), ..Default::default() })
    }

    #[test]
    fn the_neutral_kit_is_always_there() {
        let dir = tempfile::tempdir().unwrap();
        let kits = find(dir.path());
        assert_eq!(
            kits.describe(),
            json!({"kits": [{"id": "neutral", "label": "Neutral", "version": "0.1.0", "from": "sheet-canvas"}]})
        );
        install(dir.path(), "neutral", r#""tokens":{}"#);
        let kits = find(dir.path());
        assert_eq!((kits.kits.len(), kits.problems.len()), (1, 1));
    }

    #[test]
    fn an_installed_kit_brings_its_colours_font_and_add_on() {
        let dir = tempfile::tempdir().unwrap();
        let kit = install(
            dir.path(),
            "acme",
            r#""tokens":{"light":"light.json","base":"base.json"},"canvases":{"sheet":"sheet"}"#,
        );
        write(kit.join("light.json"), r##"{"color":{"accent":{"$value":"#0b5d4b"}}}"##);
        write(kit.join("base.json"), r#"{"font":{"sans":{"$value":["Acme Sans","Arial"]}}}"#);
        write(
            kit.join("sheet/sheet.json"),
            r#"{"version":1,"reviewer":"reviewer.md","formats":{"bps":"0"}}"#,
        );
        write(kit.join("sheet/reviewer.md"), "Check the units.");
        let kits = find(dir.path());
        let acme = &kits.kits[1];
        assert_eq!(acme.sheet.notes, Vec::<String>::new());
        assert_eq!(acme.sheet.font.family, "Acme Sans");
        assert_eq!(acme.sheet.formats["bps"], "0");
        assert_eq!(acme.sheet.excel_theme().link.to_string(), "#0b5d4b");
        assert_eq!((acme.reviewer.as_str(), acme.origin), ("Check the units.", Origin::Plugin));
        assert!(acme.addon.as_ref().unwrap().ends_with("kit/sheet"));
    }

    #[test]
    fn a_kit_without_sheet_styles_works_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), "acme", r#""tokens":{}"#);
        let kits = find(dir.path());
        assert_eq!(kits.kits[1].sheet.roles, kits.kits[0].sheet.roles);
        assert_eq!(kits.kits[1].sheet.font.family, "Inter");
        assert_eq!(
            kits.describe()["kits"][1]["notes"],
            json!(["Acme has no styles for sheets, so they are worked out from its colors."])
        );
    }

    #[test]
    fn a_workbook_keeps_its_kit_and_hears_about_versions() {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), "acme", r#""tokens":{}"#);
        let kits = find(dir.path());
        let pick = |id, version| {
            let (kit, note) = kits.for_workbook(id, version);
            (kit.sheet.id.clone(), note.unwrap_or_default())
        };
        assert_eq!(pick(None, None), ("neutral".into(), String::new()));
        assert_eq!(pick(Some("acme"), Some("1.2.0")), ("acme".into(), String::new()));
        assert!(pick(Some("acme"), Some("1.1.0")).1.contains("an older version of Acme: 1.1.0"));
        assert!(pick(Some("acme"), Some("1.10.0")).1.contains("a newer version"));
        let (id, note) = pick(Some("gone"), Some("1.0.0"));
        assert!(id == "neutral" && note.contains("not installed"), "{note}");
    }
}
