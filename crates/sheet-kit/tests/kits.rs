use serde_json::{Value, json};
use sheet_kit::color::{contrast, difference};
use sheet_kit::{ChartStyle, KitSource, RULES, Severity, SheetKit, Theme, neutral_reviewer};
use sheet_model::style::{CellStyle, Color, Rgb, Role};

fn kit(light: Value, dark: Value, addon: Option<Value>) -> SheetKit {
    let group = |colors: Value| {
        let tokens = colors.as_object().unwrap().iter();
        let tokens = tokens.map(|(name, v)| (name.clone(), json!({"$value": v})));
        json!({"color": tokens.collect::<serde_json::Map<_, _>>()})
    };
    SheetKit::load(&KitSource {
        id: "acme",
        label: "Acme",
        version: "1.0.0",
        light: &group(light),
        dark: &group(dark),
        sans: None,
        addon: addon.map(|a| a.to_string()).as_deref(),
    })
}

/// Every role reads on its fill in both themes, and inputs, formulas and links look different.
fn assert_usable(kit: &SheetKit) {
    let text = Color::token("text");
    let page = Color::token("surface");
    for theme in Theme::ALL {
        let color = |c: &Color| kit.color(theme, c).unwrap();
        for role in Role::ALL {
            let style = kit.role(role);
            let ratio = contrast(
                color(style.color.as_ref().unwrap_or(&text)),
                color(style.fill.as_ref().unwrap_or(&page)),
            );
            assert!(ratio >= 4.5, "{role} reaches {ratio:.2} in {theme:?}");
        }
        for (a, b) in
            [(Role::Input, Role::Calc), (Role::Link, Role::Calc), (Role::Input, Role::Link)]
        {
            let (a, b) = (kit.role(a), kit.role(b));
            let same_marks = (a.underline, a.italic) == (b.underline, b.italic);
            let distance = difference(
                color(a.color.as_ref().unwrap_or(&text)),
                color(b.color.as_ref().unwrap_or(&text)),
            );
            assert!(!same_marks || distance >= 0.13, "{a:?} looks like {b:?} in {theme:?}");
        }
    }
}

#[test]
fn the_neutral_kit_is_complete_and_clean() {
    let kit = SheetKit::neutral();
    assert_eq!(
        (kit.id.as_str(), kit.notes.as_slice(), kit.derived.as_slice()),
        ("neutral", &[][..], &[][..])
    );
    assert_usable(&kit);
    assert_eq!(kit.formats["currency0"], "$#,##0");
    assert_eq!(kit.rules.len(), RULES.len());
    assert_eq!(kit.rules["circular-reference"], Severity::Error);
    assert!(neutral_reviewer().starts_with("# Reviewer checklist"));
    let theme = kit.excel_theme();
    assert_eq!((theme.dark1, theme.light1), (Rgb(0x1f, 0x1e, 0x1c), Rgb(255, 255, 255)));
    let accents = theme.accents.map(|accent| accent.to_string());
    assert_eq!(accents.iter().collect::<std::collections::HashSet<_>>().len(), 6, "{accents:?}");
    for file in kit.font.files.as_ref().unwrap() {
        let path =
            format!("{}/../../kits/neutral/canvases/sheet/{file}", env!("CARGO_MANIFEST_DIR"));
        assert!(std::path::Path::new(&path).is_file(), "{file}");
    }
}

#[test]
fn a_kit_without_an_add_on_gets_the_neutral_pattern_in_its_own_colours() {
    let neutral = SheetKit::neutral();
    let plain = kit(json!({}), json!({}), None);
    assert_eq!(plain.roles, neutral.roles);
    // A brand puts its chart colours in an order of its own. The neutral order is for the neutral
    // colours, where it keeps neighbours apart for people who do not see every hue.
    let palette: Vec<Color> = (1..=6).map(|n| Color::token(&format!("chart-{n}"))).collect();
    assert_eq!(plain.charts, ChartStyle { palette, ..neutral.charts });
    assert_eq!(plain.derived, Role::ALL);
    assert_eq!(
        plain.notes,
        ["Acme has no styles for sheets, so they are worked out from its colors."]
    );

    let green = kit(
        json!({"accent": "#0b5d4b", "accent-soft": "#e2f0ec"}),
        json!({"accent": "#8fd6c4", "accent-soft": "#1d332d"}),
        None,
    );
    assert_usable(&green);
    assert_eq!(green.role(Role::Input).color, Some(Color::token("accent")));
    assert_eq!(green.color(Theme::Light, &Color::token("accent")), Some(Rgb(0x0b, 0x5d, 0x4b)));
    // The kit's accent is close to the usual green for links, so links take another colour.
    assert_ne!(green.role(Role::Link).color, Some(Color::token("success")));
}

#[test]
fn derived_styles_stay_readable_and_distinct_whatever_the_colours() {
    let near_black = json!({"accent": "#1c1b1a"});
    let near_white = json!({"accent": "#f0efec"});
    assert_usable(&kit(near_black, near_white, None));
    let pale = json!({"accent": "#ffd400", "accent-soft": "#fff6c2"});
    assert_usable(&kit(pale.clone(), pale, None));
    // One grey for everything: nothing can be told apart by colour, so marks do it.
    let mut grey = json!({});
    for name in ["accent", "success", "callout-note", "callout-tip", "callout-important", "text"] {
        grey[name] = "#555555".into();
    }
    for n in 1..=6 {
        grey[format!("chart-{n}")] = "#555555".into();
    }
    let grey = kit(grey, json!({}), None);
    assert_usable(&grey);
    assert_eq!(grey.role(Role::Input).underline, Some(true));
}

#[test]
fn an_add_on_changes_what_it_names_and_the_rest_is_derived() {
    let kit = kit(
        json!({}),
        json!({}),
        Some(json!({
            "version": 1,
            "font": {"family": "Brand Sans", "excel": "Verdana", "size": 11, "files": ["fonts/brand.ttf"]},
            "roles": {"input": {"color": "#0000ff"}, "total": {"bold": true, "border": {"top": {"line": "double"}}}},
            "formats": {"currency0": "€#,##0", "bps": "0\" bps\""},
            "charts": {"palette": ["accent", "#884400"], "gridlines": false, "gap": 40, "title": {"bold": false}},
            "rules": {"unused-input": "off"},
            "template": "template.xlsx",
            "reviewer": "./reviewer.md"
        })),
    );
    assert_eq!(kit.role(Role::Input).color, Some(Color::Fixed(Rgb(0, 0, 255))));
    assert_eq!(kit.role(Role::Input).fill, None);
    assert_eq!(kit.derived.len(), 6);
    assert_eq!(kit.formats["currency0"], "€#,##0");
    assert_eq!(kit.formats["bps"], "0\" bps\"");
    assert_eq!(kit.formats["percent0"], "0%");
    assert_eq!(kit.charts.palette.len(), 2);
    assert_eq!(
        (kit.charts.gridlines.clone(), kit.charts.gap, kit.charts.title.size),
        (None, 40, 12.0)
    );
    assert_eq!(kit.rules["unused-input"], Severity::Off);
    assert_eq!(kit.rules["broken-pattern"], Severity::Warning);
    assert_eq!(kit.font.excel, "Verdana");
    assert_eq!(kit.template.as_deref(), Some("template.xlsx"));
    assert_eq!(kit.reviewer.as_deref(), Some("reviewer.md"));
    // Pure blue is hard to read on the dark page.
    assert_eq!(kit.notes.len(), 1, "{:?}", kit.notes);
    assert!(kit.notes[0].starts_with("The input style is hard to read"));
    // Two series colours, and the theme still has six accents.
    assert_eq!(kit.excel_theme().accents[1], Rgb(0x88, 0x44, 0));
}

#[test]
fn a_slip_in_an_add_on_is_reported_and_the_rest_still_applies() {
    let kit = kit(
        json!({"accent": "tomato"}),
        json!({}),
        Some(json!({
            "version": 1,
            "font": {"files": ["../secret.ttf"], "size": 500, "famly": "Brand Sans", "excel": " "},
            "roles": {"inputs": {}, "calc": {"color": "Red"}, "label": {"color": "brand-ink", "bold": true, "colour": "text"}, "total": {"size": -5}},
            "formats": {"money": "", "Currency0": "0"},
            "charts": {"palette": ["nope"], "gap": 900, "glow": 1, "title": {"size": 5000, "color": "accent"}},
            "rules": {"no-such-rule": "error", "mixed-units": "loud"},
            "template": "/etc/template.xlsx",
            "extra": 1
        })),
    );
    let notes = kit.notes.join("\n");
    for part in [
        "light color accent is not hex",
        "font.files must be",
        "font.size has a value",
        "font.excel has a value",
        "font.famly is not a field",
        "formats.Currency0 needs a name",
        "charts.title.size cannot be used",
        "roles.inputs is not a style role",
        "roles.calc was left out",
        "roles.label.color names the color brand-ink",
        "formats.money",
        "charts.palette has a value",
        "charts.gap has a value",
        "charts.glow is not",
        "rules.no-such-rule is not",
        "rules.mixed-units was left out",
        "template must be",
        "extra is not a field",
        "roles.label.colour is not a field",
        "roles.total was left out: size must be",
    ] {
        assert!(notes.contains(part), "missing `{part}` in:\n{notes}");
    }
    assert_eq!(kit.role(Role::Label).bold, Some(true));
    assert!(kit.derived.contains(&Role::Calc));
    assert_eq!(kit.template, None);
    assert_usable(&kit);
}

#[test]
fn an_add_on_from_a_newer_canvas_falls_back_to_the_kits_colours() {
    let kit = kit(json!({}), json!({}), Some(json!({"version": 2, "roles": {"input": {}}})));
    assert_eq!(kit.derived, Role::ALL);
    assert!(kit.notes[0].contains("reads version 1"));
}

#[test]
fn the_page_gets_names_with_their_values_per_theme() {
    let json = serde_json::to_value(SheetKit::neutral()).unwrap();
    assert_eq!(json["roles"]["input"]["color"], "accent");
    assert_eq!(json["colors"]["light"]["accent"], "#2b5a87");
    assert_eq!(json["colors"]["dark"]["accent"], "#8db8e6");
    assert_eq!(json["charts"]["maxSeries"], 6);
}

#[test]
fn no_series_can_be_taken_for_claudes_work() {
    let kit = SheetKit::neutral();
    for theme in [Theme::Light, Theme::Dark] {
        let claude = kit.color(theme, &Color::token("claude")).unwrap();
        for color in &kit.charts.palette {
            let color = kit.color(theme, color).unwrap();
            let apart = difference(color, claude);
            assert!(apart > 0.1, "{color:?} is close to Claude's {claude:?}");
        }
    }
}

/// Whether a text colour reads on the fill in both themes.
fn reads(kit: &SheetKit, style: &CellStyle) -> bool {
    let (text, page) = (Color::token("text"), Color::token("surface"));
    Theme::ALL.into_iter().all(|theme| {
        let text = kit.color(theme, style.color.as_ref().unwrap_or(&text)).unwrap();
        contrast(text, kit.color(theme, style.fill.as_ref().unwrap_or(&page)).unwrap()) >= 4.5
    })
}

fn with_roles(roles: Value) -> SheetKit {
    kit(json!({}), json!({}), Some(json!({"version": 1, "roles": roles})))
}

#[test]
fn derived_roles_stay_apart_from_the_ones_a_kit_gives() {
    assert_usable(&with_roles(json!({"input": {"color": "success"}})));
    assert_usable(&with_roles(json!({"link": {"color": "accent"}})));
    assert_usable(&with_roles(json!({"calc": {"color": "accent"}})));
}

#[test]
fn a_failed_check_reads_on_the_checks_own_fill() {
    let kit = with_roles(json!({"check": {"color": "text-inverse", "fill": "danger"}}));
    assert!(reads(&kit, &kit.role(Role::Check).with(&kit.failed_check)));
    let own = json!({"version": 1, "failedCheck": {"color": "danger", "fill": "danger"}});
    let kit = self::kit(json!({}), json!({}), Some(own));
    assert!(kit.notes[0].starts_with("A failed check is hard to read"), "{:?}", kit.notes);
}

#[test]
fn text_reads_even_when_a_kit_forgets_to_set_it() {
    let kit = kit(json!({"surface": "#1a1a1a"}), json!({}), None);
    assert!(reads(&kit, &CellStyle::default()));
    assert!(kit.notes.iter().any(|n| n.starts_with("In the light theme, text does not read")));
    assert!(Role::ALL.iter().all(|role| reads(&kit, kit.role(*role))));
}

#[test]
fn colours_can_be_nested_translucent_or_in_one_theme_only() {
    let light = json!({"color": {
        "surface": {"$value": "rgb(0 0 0 / 0.1)"},
        "brand": {"$description": "Ours", "ink": {"$value": "#123456"}}
    }});
    let kit = SheetKit::load(&KitSource {
        id: "acme",
        label: "Acme",
        version: "1.0.0",
        light: &light,
        dark: &Value::Null,
        sans: Some("Brand Sans"),
        addon: Some(
            r#"{"version":1,"charts":{"palette":["brand-ink"],"title":{"color":"accent"}}}"#,
        ),
    });
    assert_eq!(kit.color(Theme::Light, &Color::token("surface")), Some(Rgb(230, 230, 230)));
    assert_eq!(kit.color(Theme::Dark, &Color::token("brand-ink")), Some(Rgb(0x12, 0x34, 0x56)));
    assert_eq!(
        kit.notes,
        ["The dark theme has no color brand-ink, so the one from the other theme is used."]
    );
    assert_eq!(kit.charts.palette, [Color::token("brand-ink")]);
    assert!(kit.charts.title.bold);
    // A family of the kit's own never borrows the neutral font's files.
    assert_eq!((kit.font.family.as_str(), kit.font.files), ("Brand Sans", Some(vec![])));
    assert_eq!(with_roles(json!({})).font.files, None);
}
