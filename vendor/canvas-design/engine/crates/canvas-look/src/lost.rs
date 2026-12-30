//! Styles of the design that the painter does not know, and what on the page they are for.
//!
//! The painter names every declaration it left out of the whole stylesheet, and a kit has styles for much
//! that a design does not use. So each is marked with a custom property beside it, which the cascade
//! carries to the elements that a browser would give the style, and to no others.

use std::{collections::BTreeMap, fmt::Write};

use takumi_core::{
    layout::tree::RenderNode,
    style::{IgnoredDeclaration, IgnoredReason},
};

use crate::{boxes, css};

/// Parts of names of styles that change nothing in a still picture.
const HARMLESS: [&str; 28] = [
    "-moz-",
    "-ms-",
    "animation",
    "appearance",
    "color-scheme",
    "text-rendering",
    "webkit-",
    "caret",
    "cursor",
    "forced-color",
    "interpolate-size",
    "outline-color-",
    "overscroll",
    "pointer-events",
    "print",
    "resize",
    "scroll",
    "speak",
    "tab-size",
    "text-size-adjust",
    "touch-action",
    "transition",
    "user-select",
    "view-transition",
    "will-change",
    "@charset",
    "@property",
    "@starting-style",
];
/// Blocks with rules or declarations for elements in them. What is in any other is for something else.
const HOLDS_RULES: [&str; 5] = ["@media", "@supports", "@layer", "@scope", "@container"];
/// The longest text that names an element, in characters.
const NAME: usize = 40;
/// The most elements that one sentence names.
const NAMED: usize = 3;

/// The declarations and rules that were left out and would show, each once.
pub(crate) fn telling(ignored: &[IgnoredDeclaration]) -> Vec<&IgnoredDeclaration> {
    let shows = |it: &&IgnoredDeclaration| {
        (!it.value.is_empty() || it.property.starts_with('@'))
            && !HARMLESS.iter().any(|name| it.property.contains(name))
            // A value for one browser, beside the one for all.
            && !["-webkit-", "-moz-", "-ms-"].iter().any(|start| it.value.starts_with(start))
    };
    ignored.iter().filter(shows).collect()
}

/// Whether it is a whole rule that was left out.
pub(crate) fn is_rule(it: &IgnoredDeclaration) -> bool {
    it.reason == IgnoredReason::UnknownAtRule
}

/// What marks an element with the style that it does not get for `property`.
fn mark(property: &str) -> String {
    format!("--look-lost-{property}")
}

/// `css` with a mark beside each of the `lost` declarations, and one that takes it back beside each that
/// has the last word on the same property. Also what makes the marks count for one element alone.
pub(crate) fn marked(css: &str, lost: &[&IgnoredDeclaration]) -> String {
    let mut out = String::with_capacity(css.len() + 1024);
    for it in lost {
        let name = mark(&it.property);
        let _ = writeln!(out, "@property {name} {{ syntax: \"*\"; inherits: false }}");
    }
    out.push_str(&declarations(css, lost));
    out
}

/// The same for a page: the marks in the `style` of its elements.
pub(crate) fn marked_page(html: &str, lost: &[&IgnoredDeclaration]) -> String {
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len() + 256);
    let (mut from, mut at) = (0, 0);
    while let Some(open) = html[at..].find('<').map(|step| at + step) {
        at = open + 1;
        if !bytes.get(at).is_some_and(u8::is_ascii_alphabetic) {
            continue;
        }
        while at < bytes.len() && bytes[at] != b'>' {
            if bytes[at] != b'"' {
                at += 1;
                continue;
            }
            let start = at + 1;
            let end = html[start..].find('"').map_or(html.len(), |step| start + step);
            if html[..at].ends_with(" style=") {
                let own = &html[start..end];
                let read = own.replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">");
                let read = read.replace("&amp;", "&");
                let with = declarations(&read, lost);
                if with != read {
                    out.push_str(&html[from..start]);
                    out.push_str(&with.replace('&', "&amp;").replace('"', "&quot;"));
                    from = end;
                }
            }
            at = (end + 1).min(html.len());
        }
    }
    out.push_str(&html[from..]);
    out
}

fn declarations(css: &str, lost: &[&IgnoredDeclaration]) -> String {
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len() + 256);
    // Where the text not yet copied starts, where the scan is, and where the statement it is in starts.
    let (mut from, mut at, mut start) = (0, 0, 0);
    // For each open block, whether what it holds is for elements.
    let mut blocks: Vec<bool> = Vec::new();
    loop {
        let end = bytes.get(at).copied();
        match end {
            Some(b'\\') => {
                at += 1 + css[at + 1..].chars().next().map_or(0, char::len_utf8);
                continue;
            }
            Some(b'"' | b'\'') => {
                at = css::string(bytes, at);
                continue;
            }
            Some(b'/') if css[at..].starts_with("/*") => {
                at = css[at..].find("*/").map_or(css.len(), |step| at + step + 2);
                continue;
            }
            Some(b'(') => {
                at = css::brackets(css, at);
                continue;
            }
            Some(b'{') => {
                let name = uncommented(&css[start..at]);
                let rule = !name.starts_with('@')
                    || HOLDS_RULES.iter().any(|known| name.starts_with(known));
                blocks.push(rule && blocks.last() != Some(&false));
            }
            Some(b';' | b'}') | None => {
                if blocks.last() != Some(&false) {
                    let marks = marks(uncommented(&css[start..at]), lost);
                    if !marks.is_empty() {
                        out.push_str(&css[from..at]);
                        out.push_str(&marks);
                        from = at;
                    }
                }
                if end == Some(b'}') {
                    blocks.pop();
                }
            }
            Some(_) => {
                at += 1;
                continue;
            }
        }
        if end.is_none() {
            break;
        }
        at += 1;
        start = at;
    }
    out.push_str(&css[from..]);
    out
}

/// `text` from its first word on.
fn uncommented(text: &str) -> &str {
    let mut text = text.trim();
    while let Some((_, rest)) = text.strip_prefix("/*").and_then(|rest| rest.split_once("*/")) {
        text = rest.trim_start();
    }
    text
}

/// What to write after a declaration.
fn marks(declaration: &str, lost: &[&IgnoredDeclaration]) -> String {
    let mut out = String::new();
    let Some((name, value)) = declaration.split_once(':') else { return out };
    let (name, value) = (name.trim_end(), value.trim());
    let important = if is_important(value) { " !important" } else { "" };
    let mut done = Vec::new();
    let own = lost.iter().position(|it| it.property == name && it.value == value);
    for it in lost {
        // `border` says what `border-color` is too.
        let about = it.property.strip_prefix(name);
        if !about.is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
            || done.contains(&&it.property)
            || (own.is_some() && it.property != name)
        {
            continue;
        }
        done.push(&it.property);
        let number = own.map_or(0, |at| at + 1);
        let _ = write!(out, ";{}: {number}{important}", mark(&it.property));
    }
    out
}

fn is_important(value: &str) -> bool {
    value.to_ascii_lowercase().replace(' ', "").ends_with("!important")
}

/// An element and a style it does not get.
pub(crate) struct Found {
    /// Which of the lost ones.
    pub style: usize,
    /// What to call the element: its words, or else those around it.
    name: Option<Name>,
}

#[derive(Clone, PartialEq)]
enum Name {
    Its(String),
    Around(String),
}

/// The elements of a page that have marks.
pub(crate) fn found(root: &RenderNode, lost: &[&IgnoredDeclaration]) -> Vec<Found> {
    let names: BTreeMap<&str, String> =
        lost.iter().map(|it| (it.property.as_str(), mark(&it.property))).collect();
    let mut found = Vec::new();
    let mut left: Vec<(&RenderNode, Option<&RenderNode>)> = vec![(root, None)];
    while let Some((node, parent)) = left.pop() {
        for name in names.values() {
            let mark = node.context.style.custom_properties.get(name);
            let Some(style) = mark.and_then(|mark| mark.trim().parse::<usize>().ok()) else {
                continue;
            };
            if let Some(style) = style.checked_sub(1) {
                found.push(Found { style, name: name_of(node, parent) });
            }
        }
        let children = node.children.iter().flatten();
        left.extend(children.rev().map(|child| (child, Some(node))));
    }
    found
}

fn name_of(node: &RenderNode, parent: Option<&RenderNode>) -> Option<Name> {
    let its = words(node);
    if !its.is_empty() {
        return Some(Name::Its(its));
    }
    parent.map(words).filter(|words| !words.is_empty()).map(Name::Around)
}

/// The first words in an element, as many as fit in a name.
fn words(node: &RenderNode) -> String {
    let mut text = String::new();
    let mut left = vec![node];
    while let Some(node) = left.pop() {
        if let Some(own) = boxes::text_of(node) {
            text.push(' ');
            text.push_str(&own);
        }
        if text.chars().count() > 4 * NAME {
            break;
        }
        left.extend(node.children.iter().flatten().rev());
    }
    let mut words = String::new();
    for word in text.split_whitespace() {
        if !words.is_empty() && words.chars().count() + word.chars().count() >= NAME {
            words.push('…');
            break;
        }
        if !words.is_empty() {
            words.push(' ');
        }
        words.push_str(word);
    }
    if words.chars().count() > NAME + 1 {
        words = words.chars().take(NAME).chain(['…']).collect();
    }
    words
}

/// What people call that which a property is about.
fn aspect(property: &str) -> &'static str {
    let starts = |names: &[&str]| {
        names.iter().any(|name| {
            property.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        })
    };
    if starts(&["border-radius", "corner-shape", "clip-path", "mask", "shape-outside"]) {
        "The shape"
    } else if starts(&["border", "outline"]) {
        "The border"
    } else if starts(&["background"]) {
        "The background"
    } else if starts(&["box-shadow", "text-shadow"]) {
        "The shadow"
    } else if starts(&["text-decoration", "text-underline"]) {
        "The underline"
    } else if starts(&["color", "fill", "stroke", "accent-color"]) {
        "The color"
    } else if starts(&["opacity", "filter", "backdrop-filter", "mix-blend-mode"]) {
        "The transparency or blur"
    } else if starts(&["transform", "translate", "rotate", "scale", "perspective", "offset"]) {
        "The place or angle"
    } else if starts(&["font", "letter-spacing", "word", "text", "line", "hyphens", "white-space"])
    {
        "The text style"
    } else {
        "The layout"
    }
}

/// A sentence for each aspect of the page that may look different, in words for the person whose design
/// it is.
pub(crate) fn sentences(found: &[Found], lost: &[&IgnoredDeclaration]) -> Vec<String> {
    let mut about: Vec<(&str, Vec<&Option<Name>>)> = Vec::new();
    for one in found {
        let aspect = aspect(&lost[one.style].property);
        let at = about.iter().position(|(known, _)| *known == aspect).unwrap_or_else(|| {
            about.push((aspect, Vec::new()));
            about.len() - 1
        });
        let named = &mut about[at].1;
        if !named.contains(&&one.name) {
            named.push(&one.name);
        }
    }
    let say = |name: &Option<Name>| match name {
        Some(Name::Its(words)) => format!("\"{words}\""),
        Some(Name::Around(words)) => format!("something beside \"{words}\""),
        None => "something with no words".into(),
    };
    let sentence = |(aspect, names): &(&str, Vec<&Option<Name>>)| {
        let mut things: Vec<String> = names.iter().take(NAMED).map(|name| say(name)).collect();
        if names.len() > NAMED {
            things.push(format!("{} more", names.len() - NAMED));
        }
        let last = things.pop().unwrap_or_default();
        let things = match things.is_empty() {
            true => last,
            false => format!("{} and {last}", things.join(", ")),
        };
        format!("{aspect} of {things} may look different.")
    };
    about.iter().map(sentence).collect()
}

/// What a rule that was left out means for the person whose design it is.
pub(crate) fn of_rule(rule: &IgnoredDeclaration) -> &'static str {
    match rule.property.as_str() {
        "@container" => "What changes with the room it has may look different.",
        _ => "What has a style only in some cases may look different.",
    }
}

#[cfg(test)]
mod tests {
    use takumi::prelude::StyleSheet;

    use super::{marked_page, marks, telling};

    fn with<T>(css: &str, run: impl FnOnce(&[&super::IgnoredDeclaration]) -> T) -> T {
        let sheet = StyleSheet::parse_loosy(css);
        run(&telling(sheet.ignored_declarations()))
    }

    const CSS: &str = "a{border-color:wrong(1)}";

    #[test]
    fn marks_stand_beside_what_was_lost_and_what_takes_its_place() {
        with(CSS, |lost| {
            assert_eq!(marks("border-color:wrong(1)", lost), ";--look-lost-border-color: 1");
            assert_eq!(
                marks("border: 0 !important", lost),
                ";--look-lost-border-color: 0 !important"
            );
            assert_eq!(marks("border-top: 0", lost), "");
            let marked = |css| super::declarations(css, lost);
            assert_eq!(
                marked("/* a{;} */ a:hover{color:red;border-color: wrong(1) } b{c:url(;})}"),
                "/* a{;} */ a:hover{color:red;border-color: wrong(1) ;--look-lost-border-color: 1} b{c:url(;})}"
            );
            for css in [
                "@keyframes a{to{border-color:wrong(1)}}",
                "@font-face{border-color:wrong(1)}",
                "a{content:'border-color:wrong(1);'}",
            ] {
                assert_eq!(marked(css), css);
            }
            assert!(marked("@media x{a{border:0}}").contains("lost-border-color: 0}"));
        });
    }

    #[test]
    fn only_the_styles_of_elements_are_marked_in_a_page() {
        with(CSS, |lost| {
            let html = r#"<p title=" style=" style="font:&quot;a;&quot;;border-color:wrong(1)">< style="border:0"</p>"#;
            assert_eq!(
                marked_page(html, lost),
                html.replace("wrong(1)", "wrong(1);--look-lost-border-color: 1")
            );
        });
    }
}
