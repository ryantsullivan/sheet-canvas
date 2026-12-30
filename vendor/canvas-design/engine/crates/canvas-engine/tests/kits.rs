//! Finding kit plugins, on folders laid out the way Claude Code leaves them.

use std::fs;
use std::path::{Path, PathBuf};

use canvas_engine::kits::{
    FoundKits, KitSearch, KitSettings, KitSource, Tokens, accepts, change_project_config, discover,
    newer,
};
use serde_json::{Value, json};

mod support;

/// A throwaway folder standing in for a person's machine.
struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Home {
    fn new() -> Self {
        let home = Self(support::temp_dir("kits"));
        fs::create_dir_all(home.path("project")).unwrap();
        home
    }

    fn path(&self, path: &str) -> PathBuf {
        self.0.join(path)
    }

    fn write(&self, path: &str, json: Value) {
        write(&self.path(path), json);
    }

    fn search(&self) -> KitSearch {
        KitSearch {
            config_dir: Some(self.path("config")),
            root: Some(self.path("project")),
            ..Default::default()
        }
    }

    /// A kit plugin in `dir`, with the id `<name>` and the label `<name> <version>`.
    fn kit(&self, dir: &str, name: &str, version: &str) -> PathBuf {
        self.write(
            &format!("{dir}/.claude-plugin/plugin.json"),
            json!({"name": name, "version": version}),
        );
        self.write(&format!("{dir}/kit/kit.json"), kit_json(name, version));
        self.path(dir)
    }

    fn install(&self, entries: &[(&str, &Path, Option<&str>)]) {
        let mut plugins = json!({});
        for (id, path, project) in entries {
            let mut entry = json!({"scope": "user", "installPath": path});
            if let Some(project) = project {
                entry["scope"] = "project".into();
                entry["projectPath"] = json!(self.path(project));
            }
            plugins[*id] = json!([entry]);
        }
        self.write(
            "config/plugins/installed_plugins.json",
            json!({"version": 2, "plugins": plugins}),
        );
    }
}

fn write(path: &Path, json: Value) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, json.to_string()).unwrap();
}

fn kit_json(id: &str, version: &str) -> Value {
    json!({"canvasKit": 1, "id": id, "label": format!("{id} {version}"), "version": version, "tokens": {}})
}

fn labels(found: &FoundKits) -> Vec<&str> {
    found.kits.iter().map(|k| k.label.as_str()).collect()
}

#[test]
fn installed_kits_are_listed_and_leftover_versions_are_not() {
    let home = Home::new();
    let cache = "config/plugins/cache/market";
    home.kit(&format!("{cache}/acme/1.0.0"), "acme", "1.0.0");
    let acme = home.kit(&format!("{cache}/acme/1.1.0"), "acme", "1.1.0");
    home.kit(&format!("{cache}/removed/1.0.0"), "removed", "1.0.0");
    // A plugin that is not a kit.
    let tool = home.path(&format!("{cache}/tool/1.0.0"));
    write(&tool.join(".claude-plugin/plugin.json"), json!({"name": "tool"}));
    fs::create_dir_all(tool.join("kit/parts")).unwrap();
    home.install(&[("acme@market", &acme, None), ("tool@market", &tool, None)]);

    let found = discover(&home.search());
    assert_eq!(labels(&found), ["acme 1.1.0"]);
    assert_eq!(found.kits[0].source, KitSource::Plugin);
    assert_eq!(found.kits[0].plugin, "acme");
    assert_eq!(found.problems, []);
}

#[test]
fn a_plugin_switched_off_or_installed_for_another_project_is_left_out() {
    let home = Home::new();
    let kit = |name: &str| home.kit(&format!("config/plugins/cache/m/{name}/1.0.0"), name, "1.0.0");
    let (off, back_on, here, there) = (kit("off"), kit("back-on"), kit("here"), kit("there"));
    home.install(&[
        ("off@m", &off, None),
        ("back-on@m", &back_on, None),
        ("here@m", &here, Some("project")),
        ("there@m", &there, Some("other-project")),
    ]);
    home.write(
        "config/settings.json",
        json!({"enabledPlugins": {"off@m": false, "back-on@m": false}}),
    );
    home.write(
        "project/.claude/settings.json",
        json!({"enabledPlugins": {"back-on@m": true, "here@m": true, "there@m": true}}),
    );

    assert_eq!(labels(&discover(&home.search())), ["back-on 1.0.0", "here 1.0.0"]);

    // The organization has the last word, in the main file or a drop-in.
    home.write("managed/managed-settings.json", json!({"enabledPlugins": {"here@m": false}}));
    home.write(
        "managed/managed-settings.d/10-kits.json",
        json!({"enabledPlugins": {"back-on@m": false, "off@m": true}}),
    );
    let search = KitSearch { managed_dir: Some(home.path("managed")), ..home.search() };
    assert_eq!(labels(&discover(&search)), ["off 1.0.0"]);
}

#[test]
fn synced_plugins_are_found_with_or_without_an_install_list() {
    let home = Home::new();
    // Synced folders can be named by an id, so the settings are matched by the plugin's name.
    home.kit("config/plugins/synced/account/0f3a", "acme", "2.0.0");
    home.kit("config/plugins/synced/account/77b1", "quiet", "1.0.0");
    home.write("config/settings.json", json!({"enabledPlugins": {"quiet@synced": false}}));
    assert_eq!(labels(&discover(&home.search())), ["acme 2.0.0"]);
    // The canvas plugin can be synced too, right beside the one switched off.
    let own = home.path("config/plugins/synced/account/0f3a");
    let search = KitSearch { plugin_root: Some(own), ..home.search() };
    assert_eq!(labels(&discover(&search)), ["acme 2.0.0"]);
    home.install(&[]);
    assert_eq!(labels(&discover(&home.search())), ["acme 2.0.0"]);

    // After a switch of account, the old account's folder is left behind.
    std::thread::sleep(std::time::Duration::from_millis(20));
    home.kit("config/plugins/synced/a-new-account/11aa", "other", "1.0.0");
    fs::write(home.path("config/plugins/synced/a-new-account/.last-complete-round"), "1").unwrap();
    assert_eq!(labels(&discover(&home.search())), ["other 1.0.0"]);
}

#[test]
fn a_marketplace_folder_is_read_in_place() {
    let home = Home::new();
    let cached = home.kit("config/plugins/cache/m/acme/1.0.0", "acme", "1.0.0");
    home.kit("market/acme", "acme", "2.0.0");
    let install = |relative: &str| {
        home.write(
            "config/plugins/installed_plugins.json",
            json!({"version": 2, "plugins": {"acme@m": [{"scope": "user", "installPath": cached,
                "entryDeclarations": {"relativeSource": relative}}]}}),
        );
        labels(&discover(&home.search())).join(", ")
    };
    home.write(
        "config/plugins/known_marketplaces.json",
        json!({"m": {"source": {"source": "directory", "path": home.path("market")}}}),
    );
    assert_eq!(install("./acme"), "acme 2.0.0");
    assert_eq!(install("./moved"), "acme 1.0.0");
}

#[test]
fn a_project_plugin_needs_the_project_settings_to_name_it() {
    let home = Home::new();
    let acme = home.kit("config/plugins/cache/m/acme/1.0.0", "acme", "1.0.0");
    home.install(&[("acme@m", &acme, Some("project"))]);
    assert_eq!(labels(&discover(&home.search())), Vec::<&str>::new());
    home.write("project/.claude/settings.json", json!({"enabledPlugins": {"acme@m": true}}));
    assert_eq!(labels(&discover(&home.search())), ["acme 1.0.0"]);
    fs::create_dir_all(home.path("project/packages/app")).unwrap();
    let below = KitSearch { root: Some(home.path("project/packages/app")), ..home.search() };
    assert_eq!(labels(&discover(&below)), ["acme 1.0.0"]);
}

#[test]
fn without_an_install_list_the_cache_and_the_neighbours_are_scanned() {
    let home = Home::new();
    home.kit("config/plugins/cache/m/acme/1.0.0", "acme", "1.0.0");
    let old = home.kit("config/plugins/cache/m/acme/1.2.0", "acme", "1.2.0");
    fs::write(old.join(".orphaned_at"), "0").unwrap();
    home.kit("plugins/beside", "beside", "1.0.0");
    let own = home.path("plugins/own");
    fs::create_dir_all(&own).unwrap();
    let search = KitSearch { plugin_root: Some(own), ..home.search() };
    assert_eq!(labels(&discover(&search)), ["acme 1.0.0", "beside 1.0.0"]);
    let nowhere = KitSearch { config_dir: None, ..search.clone() };
    assert_eq!(labels(&discover(&nowhere)), ["beside 1.0.0"]);
    home.write("config/settings.json", json!({"enabledPlugins": {"acme@m": false}}));
    assert_eq!(labels(&discover(&search)), ["beside 1.0.0"]);

    // With a list, the list is the truth.
    home.install(&[]);
    assert_eq!(labels(&discover(&search)), Vec::<&str>::new());
}

#[test]
fn the_kit_path_works_alone_and_wins_over_an_installed_copy() {
    let home = Home::new();
    let local = home.kit("work/acme", "acme", "0.1.0");
    let plugin = KitSearch { config_dir: None, local: Some(local.clone()), ..home.search() };
    assert_eq!(labels(&discover(&plugin)), ["acme 0.1.0"]);

    let installed = home.kit("config/plugins/cache/m/acme/3.0.0", "acme", "3.0.0");
    home.install(&[("acme@m", &installed, None)]);
    let folder = KitSearch { local: Some(local.join("kit")), ..home.search() };
    let found = discover(&folder);
    assert_eq!(labels(&found), ["acme 0.1.0"]);
    assert_eq!(found.kits[0].source, KitSource::Local);

    // A path that holds no kit is reported, and the installed kit still works.
    let wrong = KitSearch { local: Some(home.path("nowhere")), ..home.search() };
    let found = discover(&wrong);
    assert_eq!(labels(&found), ["acme 3.0.0"]);
    assert_eq!(found.problems[0].errors, ["kit.json is missing or is not valid JSON."]);
}

#[test]
fn a_broken_kit_is_reported_with_every_reason() {
    let home = Home::new();
    let bad = home.kit("config/plugins/cache/m/bad/1.0.0", "bad", "1.0.0");
    write(
        &bad.join("kit/kit.json"),
        json!({
            "canvasKit": 2, "id": "Bad", "label": " ", "version": "one",
            "tokens": {"light": "../light.json", "sepia": "sepia.json"},
            "fonts": [{"family": "a;b", "file": "a.ttf", "weight": "900 100", "style": "bold"}],
            "logo": "https://logo.example/a.svg", "icons": ".icons", "canvases": {"sheet": "/sheet"}
        }),
    );
    home.install(&[("bad@m", &bad, None)]);
    let found = discover(&home.search());
    assert!(found.kits.is_empty());
    assert_eq!(found.problems[0].name, "bad");
    let errors = found.problems[0].errors.join("\n");
    for part in [
        "canvasKit 2 is not",
        "id must be",
        "label must be",
        "version must be",
        "tokens.light points outside",
        "tokens.sepia is not",
        "fonts[0].family",
        "fonts[0].file should be a .woff2",
        "fonts[0].weight",
        "fonts[0].style",
        "logo is an absolute path or a URL",
        "icons points at a hidden",
        "canvases.sheet is an absolute path",
    ] {
        assert!(errors.contains(part), "missing `{part}` in:\n{errors}");
    }
}

#[test]
fn a_kit_with_components_says_where_they_are() {
    let home = Home::new();
    let mut kit = kit_json("acme", "1.0.0");
    for (key, value) in [
        ("description", json!(" Calm and exact. ")),
        (
            "components",
            json!({
                "import": "@kit",
                "catalog": "./components/catalog.json",
                "module": "dist/kit.js",
                "styles": "dist/kit.css"
            }),
        ),
        ("importMap", json!({"@acme/charts": "lib/charts.js"})),
        ("rules", json!("rules.json")),
        ("guide", json!("guide.md")),
    ] {
        kit[key] = value;
    }
    home.write("acme/kit.json", kit.clone());
    let search = KitSearch { local: Some(home.path("acme")), ..home.search() };
    let found = discover(&search);
    assert_eq!(found.problems, []);
    let read = &found.kits[0];
    assert_eq!(read.description.as_deref(), Some("Calm and exact."));
    let components = read.components.as_ref().unwrap();
    assert_eq!(components.import, "@kit");
    assert_eq!(components.catalog, "components/catalog.json");
    assert_eq!(read.import_map["@acme/charts"], "lib/charts.js");
    assert!(read.warnings.is_empty());
    // A page reads the same names as in kit.json.
    let sent = serde_json::to_value(read).unwrap();
    assert_eq!(sent["importMap"]["@acme/charts"], "lib/charts.js");
    assert_eq!(
        (read.rules.as_deref(), read.guide.as_deref()),
        (Some("rules.json"), Some("guide.md"))
    );

    kit["description"] = "a".repeat(301).into();
    kit["components"] = json!({"import": "https://kit.example", "module": "kit.ts"});
    kit["importMap"] = json!({"../x": "x.js", "charts": "../charts.js", "react": "react.js"});
    kit["rules"] = json!("rules.md");
    home.write("acme/kit.json", kit);
    // The kit still loads; only the broken parts are left out.
    let found = discover(&search);
    assert_eq!(found.problems, []);
    let read = &found.kits[0];
    assert!(read.components.is_none() && read.import_map.is_empty() && read.rules.is_none());
    assert_eq!(read.guide.as_deref(), Some("guide.md"));
    let mut warnings = read.warnings.clone();
    warnings.sort();
    assert_eq!(
        warnings,
        [
            "components.catalog must be a path relative to kit.json.",
            "components.import must be the name a design imports from, such as \"@kit\".",
            "components.module should be a .js file.",
            "components.styles must be a path relative to kit.json.",
            "description must be a sentence or two on the look, up to 300 characters.",
            "importMap.../x is not a module name. Use lowercase names such as charts or @acme/charts.",
            "importMap.charts points outside the kit folder. Keep every file inside it.",
            "importMap.react is supplied by the page. Leave it out.",
            "rules should be a .json file.",
        ]
    );
}

#[test]
fn the_name_of_the_components_stays_taken_when_they_are_broken() {
    let home = Home::new();
    let mut kit = kit_json("acme", "1.0.0");
    kit["components"] =
        json!({"import": "@kit", "catalog": "c.yaml", "module": "k.js", "styles": "k.css"});
    kit["importMap"] = json!({"@kit": "other.js"});
    home.write("acme/kit.json", kit);
    let found = discover(&KitSearch { local: Some(home.path("acme")), ..home.search() });
    assert!(found.kits[0].import_map.is_empty());
    assert_eq!(found.kits[0].warnings.len(), 2);
}

#[test]
fn the_plugin_version_stands_in_for_a_missing_one() {
    let home = Home::new();
    let dir = home.kit("work/acme", "acme", "v1.2");
    let mut kit = kit_json("acme", "");
    kit.as_object_mut().unwrap().remove("version");
    write(&dir.join("kit/kit.json"), kit);
    let found = discover(&KitSearch { local: Some(dir), ..Default::default() });
    assert_eq!(found.kits[0].version, "1.2.0");
}

#[test]
fn versions_compare_as_numbers() {
    let order =
        ["1.0.0-9", "1.0.0-beta", "1.0.0-beta.9", "1.0.0-beta.10", "1.0.0", "1.9.2", "1.10.0"];
    for (i, a) in order.iter().enumerate() {
        for (j, b) in order.iter().enumerate() {
            assert_eq!(newer(a, b), i > j, "{a} and {b}");
        }
    }
    assert!(!newer("1.0.0+a", "1.0.0"));
}

#[test]
fn a_slip_in_a_token_file_keeps_the_neutral_values() {
    let home = Home::new();
    let dir = home.kit("work/acme", "acme", "1.0.0+build.5");
    let mut kit = kit_json("acme", "");
    kit.as_object_mut().unwrap().remove("version");
    kit["tokens"] = json!({"light": "light.json", "dark": "dark.json", "base": "base.json"});
    write(&dir.join("kit/kit.json"), kit);
    write(&dir.join("kit/light.json"), json!({"color": "#0b5d4b"}));
    write(
        &dir.join("kit/dark.json"),
        json!({"color": {"accent": {"$value": "#9ad"}, "text": {"$value": true},
            "danger": {"value": "#f00"}}, "$description": "Dark"}),
    );
    let found = discover(&KitSearch { local: Some(dir), ..Default::default() });
    assert_eq!(found.kits[0].version, "1.0.0+build.5");
    let (tokens, problems) = found.kits[0].read_tokens();
    let neutral = Tokens::neutral();
    assert_eq!(tokens.light, neutral.light);
    assert_eq!(Tokens::value(&tokens.dark, "color.accent"), Some(&json!("#9ad")));
    assert_eq!(
        Tokens::value(&tokens.dark, "color.text"),
        Tokens::value(&neutral.dark, "color.text")
    );
    assert_eq!(
        Tokens::value(&tokens.dark, "color.danger"),
        Tokens::value(&neutral.dark, "color.danger")
    );
    assert_eq!(
        problems,
        [
            "base.json is missing or is not a JSON object.",
            "dark.json: color.danger.value should be a group or a token with a $value.",
            "dark.json: color.text needs a text, number or list value.",
            "dark.json: color.danger should be a token with a $value.",
            "light.json: color should be a group or a token with a $value.",
        ]
    );
}

#[test]
fn the_fixture_kit_reads_and_its_tokens_merge_over_the_neutral_ones() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../test/fixtures/kit");
    let found = discover(&KitSearch { local: Some(fixture), ..Default::default() });
    assert_eq!(found.problems, []);
    let kit = &found.kits[0];
    let (tokens, problems) = kit.read_tokens();
    assert_eq!(problems, Vec::<String>::new());
    let neutral = Tokens::neutral();
    let accent = |t: &Tokens| Tokens::value(&t.light, "color.accent").cloned();
    assert_ne!(accent(&tokens), accent(&neutral));
    assert_eq!(
        Tokens::value(&tokens.light, "color.danger"),
        Tokens::value(&neutral.light, "color.danger")
    );
    assert!(kit.file(&kit.tokens["light"]).is_some());
    assert!(kit.file("../README.md").is_none());
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_kit_is_not_followed() {
    let home = Home::new();
    let dir = home.kit("work/acme", "acme", "1.0.0");
    fs::write(home.path("secret.txt"), "secret").unwrap();
    std::os::unix::fs::symlink(home.path("secret.txt"), dir.join("kit/logo.svg")).unwrap();
    let found = discover(&KitSearch { local: Some(dir), ..Default::default() });
    assert!(found.kits[0].file("logo.svg").is_none());
}

#[test]
fn a_kit_the_project_is_making_is_offered_until_the_project_is_locked() {
    let home = Home::new();
    let installed = home.kit("cache/acme", "acme", "1.0.0");
    home.install(&[("acme@market", &installed, None)]);
    home.kit("project/kits/acme", "acme", "1.1.0-dev");
    home.kit("project/kits/other", "other", "0.1.0");
    let config = |json| home.write("project/.canvas/config.json", json);

    config(json!({"kitDev": ["kits/acme", "kits/other", "../cache/acme"]}));
    let found = discover(&home.search());
    assert_eq!(labels(&found), ["acme 1.1.0-dev", "other 0.1.0"]);
    assert_eq!(found.kits[0].source, KitSource::Local);
    assert_eq!(
        KitSettings::read(&home.path("project")).problems,
        [".canvas/config.json: kitDev must be a kit folder inside the project, or a list of them."]
    );

    let other = home.kit("cache/other", "other", "2.0.0");
    home.install(&[("acme@market", &installed, None), ("other@market", &other, None)]);
    config(json!({"kit": "acme", "locked": true, "kitDev": "kits/acme"}));
    let found = discover(&home.search());
    assert_eq!(labels(&found), ["acme 1.0.0"]);
}

#[test]
fn a_project_names_its_kit_and_can_be_held_to_it() {
    let home = Home::new();
    let root = home.path("project");
    assert_eq!(KitSettings::read(&root), KitSettings::default());
    assert_eq!(KitSettings::default().choose(None), (None, None));

    home.write(
        "project/.canvas/config.json",
        json!({"kit": "acme", "kitVersions": "^1.2.0", "mine": 1}),
    );
    let settings = KitSettings::read(&root);
    assert_eq!(settings.choose(None), (Some("acme".into()), None));
    assert_eq!(settings.choose(Some("other")), (Some("other".into()), None));
    assert_eq!(settings.version_problem("acme", "1.3.0"), None);
    assert_eq!(settings.version_problem("other", "9.0.0"), None);
    assert_eq!(
        settings.version_problem("acme", "2.0.0").unwrap(),
        "This project accepts version ^1.2.0 of the kit `acme`, and 2.0.0 is installed."
    );

    let changes = json!({"locked": true, "kitVersions": null});
    change_project_config(&root, changes.as_object().unwrap().clone()).unwrap();
    let text = fs::read_to_string(home.path("project/.canvas/config.json")).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({"kit": "acme", "locked": true, "mine": 1})
    );
    let (kit, problem) = KitSettings::read(&root).choose(Some("other"));
    assert_eq!(kit.as_deref(), Some("acme"));
    assert_eq!(problem.unwrap(), "This project is locked to the kit `acme`.");

    // A lock with nothing to lock to is a slip, and so is a file that is not JSON.
    home.write("project/.canvas/config.json", json!({"locked": "yes", "kit": "No Such"}));
    let settings = KitSettings::read(&root);
    assert!(!settings.locked);
    assert_eq!(settings.problems.len(), 3);
    fs::write(home.path("project/.canvas/config.json"), "{ <<<").unwrap();
    assert!(KitSettings::read(&root).problems[0].contains("is not valid JSON"));
    assert!(change_project_config(&root, Default::default()).is_err());
}

#[test]
fn a_range_says_which_versions_a_project_accepts() {
    for (range, yes, no) in [
        ("1.2.0", "1.2.0", "1.2.1"),
        ("1.2.0-rc.1", "1.2.0-rc.1", "1.2.0"),
        ("1", "1.9.0", "2.0.0"),
        ("1.x", "1.0.0", "1.0.0-beta"),
        ("1.2", "1.2.9", "1.3.0"),
        ("^1.2.0", "1.10.0", "1.1.9"),
        ("^1.2.0", "1.2.0", "2.0.0"),
        ("^0.2.1", "0.2.3", "0.3.0"),
        ("^0.0.3", "0.0.3", "0.0.4"),
        ("~1.2.3", "1.2.4", "1.3.0"),
        ("*", "7.0.0", "seven"),
        ("^0.0", "0.0.9", "0.1.0"),
    ] {
        assert!(accepts(range, yes), "{range} takes {yes}");
        assert!(!accepts(range, no), "{range} refuses {no}");
    }
    for range in ["", "^", "one", "1.2.3.4", ">=1", "1..2"] {
        assert!(!accepts(range, "1.2.3"), "{range}");
    }
}
