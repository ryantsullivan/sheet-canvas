//! What a kit looks like: its stylesheet, and which of its colours are hard to read. These say the
//! same as `kitCss` and `contrastReport` in `src/kit/`, and a test holds the two together.

use serde::Serialize;
use serde_json::Value;

use super::{Kit, Tokens};
use crate::color::{Color, contrast};

/// The colour pairs every theme must pass, with the ratio each needs: `CONTRAST_PAIRS` in
/// `src/kit/contrast.ts`.
pub const CONTRAST_PAIRS: [(&str, &str, f64); 39] = [
    ("text", "surface", 4.5),
    ("text", "canvas", 4.5),
    ("text", "surface-sunken", 4.5),
    ("text-muted", "surface", 4.5),
    ("text-muted", "surface-raised", 4.5),
    ("text-muted", "canvas", 4.5),
    ("text-faint", "surface", 4.5),
    ("text-faint", "surface-raised", 4.5),
    ("accent", "surface", 4.5),
    ("accent-text", "accent", 4.5),
    ("claude", "surface", 4.5),
    ("claude-text", "claude", 4.5),
    ("insert", "insert-soft", 4.5),
    ("delete", "delete-soft", 4.5),
    ("text", "comment", 4.5),
    ("text", "comment-active", 4.5),
    ("text", "highlight", 4.5),
    ("text", "selection", 4.5),
    ("danger", "surface", 4.5),
    ("warning", "surface", 4.5),
    ("callout-note", "surface", 4.5),
    ("callout-tip", "surface", 4.5),
    ("callout-important", "surface", 4.5),
    ("callout-warning", "surface", 4.5),
    ("callout-caution", "surface", 4.5),
    ("focus", "surface", 3.0),
    ("focus", "canvas", 3.0),
    ("border-strong", "surface", 1.5),
    ("syntax-comment", "surface-sunken", 4.5),
    ("syntax-keyword", "surface-sunken", 4.5),
    ("syntax-string", "surface-sunken", 4.5),
    ("syntax-number", "surface-sunken", 4.5),
    ("syntax-function", "surface-sunken", 4.5),
    ("syntax-type", "surface-sunken", 4.5),
    ("syntax-attr", "surface-sunken", 4.5),
    ("syntax-tag", "surface-sunken", 4.5),
    ("syntax-meta", "surface-sunken", 4.5),
    ("syntax-inserted", "surface-sunken", 4.5),
    ("syntax-deleted", "surface-sunken", 4.5),
];

/// A pair of colours that is too hard to read in one theme.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ContrastFailure {
    /// `light` or `dark`.
    pub theme: &'static str,
    pub foreground: String,
    pub background: String,
    /// Rounded down to two places. `None` when a colour could not be read.
    pub ratio: Option<f64>,
    pub minimum: f64,
    pub message: String,
}

impl Tokens {
    /// The pairs in `pairs` (foreground, background, ratio needed) that fall short in either theme.
    pub fn contrast_failures<'a>(
        &self,
        pairs: impl IntoIterator<Item = (&'a str, &'a str, f64)> + Clone,
    ) -> Vec<ContrastFailure> {
        let mut out = Vec::new();
        for (theme, colors) in [("light", &self.light), ("dark", &self.dark)] {
            let color = |role: &str| {
                let group = colors.get("color")?;
                Color::parse(group.get(role)?.get("$value")?.as_str()?)
            };
            for (foreground, background, minimum) in pairs.clone() {
                let ratio = color(foreground)
                    .zip(color(background))
                    .map(|(foreground, background)| contrast(foreground, background));
                if ratio.is_some_and(|ratio| ratio >= minimum) {
                    continue;
                }
                let ratio = ratio.map(|ratio| (ratio * 100.0).floor() / 100.0);
                let message = match ratio {
                    Some(ratio) => format!(
                        "In the {theme} theme, {foreground} on {background} reaches {ratio}:1; it needs {minimum}:1."
                    ),
                    None => format!(
                        "In the {theme} theme, {foreground} or {background} could not be read as a colour."
                    ),
                };
                out.push(ContrastFailure {
                    theme,
                    foreground: foreground.into(),
                    background: background.into(),
                    ratio,
                    minimum,
                    message,
                });
            }
        }
        out
    }
}

/// The CSS variables of a token file, by the names in `tokens.css`: `color.accent` is
/// `--color-accent`. A name or value that could break out of its declaration is left out.
pub fn css_variables(group: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    flatten(group, "-", &mut out);
    out.retain(|(name, value)| is_safe_name(name) && is_safe_css(value));
    out
}

fn flatten(group: &Value, prefix: &str, out: &mut Vec<(String, String)>) {
    for (key, node) in group.as_object().into_iter().flatten() {
        if key.starts_with('$') || !node.is_object() {
            continue;
        }
        let name = format!("{prefix}-{key}");
        match node.get("$value") {
            Some(value) => out.push((name, css_value(value))),
            None => flatten(node, &name, out),
        }
    }
}

/// A token's `$value` as CSS: a list of numbers is a curve, a list of names a font stack.
pub fn css_value(value: &Value) -> String {
    let plain = |value: &Value| match value {
        Value::String(text) => text.clone(),
        // 1.0 is written 1, as JavaScript does.
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), |n| n.to_string()),
        other => other.to_string(),
    };
    let Value::Array(items) = value else { return plain(value) };
    let parts: Vec<String> = items.iter().map(plain).collect();
    if items.iter().all(Value::is_number) {
        return format!("cubic-bezier({})", parts.join(", "));
    }
    let quoted = |part: String| {
        if part.contains(char::is_whitespace) { format!("'{part}'") } else { part }
    };
    parts.into_iter().map(quoted).collect::<Vec<_>>().join(", ")
}

/// Whether a token's name can be part of a CSS variable's.
pub fn is_safe_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

/// Whether a value can go into a stylesheet as it is: nothing in it ends the declaration, opens a
/// comment, loads a file or leaves a quote or bracket open.
pub fn is_safe_css(value: &str) -> bool {
    // Without spaces, so that `url (` is found too.
    let tight: String = value.to_lowercase().split_whitespace().collect();
    !value.contains(|c| "{};<>\\\n\r".contains(c))
        && !["/*", "*/", "url(", "image-set(", "src(", "@import", "expression("]
            .iter()
            .any(|bad| tight.contains(bad))
        && is_closed(value)
}

fn is_closed(value: &str) -> bool {
    let mut open = Vec::new();
    for c in value.chars() {
        match (open.last(), c) {
            (Some(&quote @ ('"' | '\'')), c) => {
                if c == quote {
                    open.pop();
                }
            }
            (_, '"' | '\'') => open.push(c),
            (_, '(') => open.push(')'),
            (_, '[') => open.push(']'),
            (last, ')' | ']') => {
                if last != Some(&c) {
                    return false;
                }
                open.pop();
            }
            _ => {}
        }
    }
    open.is_empty()
}

impl Kit {
    /// The kit's stylesheet: its fonts, then its tokens as variables for light and dark, scoped to
    /// `[data-kit="<id>"]`. `url` turns a path in the kit into what the page loads it from.
    pub fn stylesheet(&self, tokens: &Tokens, url: impl Fn(&str) -> String) -> String {
        let mut css = format!("/* Brand kit {} {}. */\n", self.id, self.version);
        for font in &self.fonts {
            let url = url(&font.file).replace('\\', "\\\\").replace('"', "\\\"");
            let url = url.replace(['\n', '\r', '\x0c'], " ");
            css += &format!(
                "\n@font-face {{\n  font-family: \"{}\";\n  src: url(\"{url}\") format('woff2');\n  font-weight: {};\n  font-style: {};\n  font-display: swap;\n}}\n",
                font.family,
                font.weight,
                if font.italic { "italic" } else { "normal" },
            );
        }
        let rule = |root: &str, files: &[&Value], scheme: &str| {
            let kit = format!("[data-kit=\"{}\"]", self.id);
            let lines: String = files
                .iter()
                .flat_map(|file| css_variables(file))
                .map(|(name, value)| format!("  {name}: {value};\n"))
                .collect();
            format!("\n{root}{kit},\n{root} {kit} {{\n{lines}  color-scheme: {scheme};\n}}\n")
        };
        css += &rule(":root", &[&tokens.base, &tokens.light], "light");
        css += &rule(":root[data-theme=\"dark\"]", &[&tokens.dark], "dark");
        css += "\n@media (prefers-color-scheme: dark) {";
        css += &rule(":root:not([data-theme=\"light\"])", &[&tokens.dark], "dark");
        css + "}\n"
    }
}
