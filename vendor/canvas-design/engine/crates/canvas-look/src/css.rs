//! Styles the painter has no words for, written another way.
//!
//! The page writes a control's state into its markup (`write` in `js/page.js`), and the selectors for
//! that state are changed here to match.

/// What a browser does for elements with no styles of their own. In a layer named first, so that any
/// style in the design wins. `--look-…` properties are set by [`rewrite`] and the page.
pub const BASE: &str = r#"@layer look {
  html { background: white; }
  body { min-height: 100vh; }
  :where(input:not([type=hidden]), textarea, select, button, progress, meter) { display: inline-block; }
  [hidden]:not([hidden=until-found]), dialog:not([open]), [popover]:not([data-look-open]),
  input[data-look-type=hidden] { display: none; }
  :where(dialog[open], [data-look-open]) {
    display: block; position: absolute; left: 0; right: 0; margin: auto; padding: 1em; color: black;
    width: fit-content; height: fit-content; background: white; border: 2px solid black;
  }
  :where([data-look-modal], [data-look-open]) { position: fixed; top: 0; bottom: 0; z-index: 2147483647; }
  :where([data-look-open]) { padding: 0.25em; }
  :where(input[data-look-type=checkbox], input[data-look-type=radio]) {
    box-sizing: border-box; width: 13px; height: 13px; margin: 3px 3px 3px 4px; padding: 0;
    border: var(--look-native, 1px solid #767676); background-color: var(--look-native, #fff);
    background-position: center; background-size: 100% 100%; border-radius: 2.5px;
  }
  :where(input[data-look-type=radio]) { margin: 3px 3px 0 5px; border-radius: 50%; }
  :where(input[data-look-type=checkbox][checked], input[data-look-type=checkbox][data-look-mixed]) {
    border-color: var(--look-native, #0075ff); background-color: var(--look-native, #0075ff);
  }
  :where(input[data-look-type=checkbox][checked]) {
    background-image: var(--look-native, url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 11 11'%3E%3Cpath d='M1.8 5.6l2.5 2.5 5-5.4' fill='none' stroke='white' stroke-width='1.7'/%3E%3C/svg%3E"));
  }
  :where(input[data-look-type=checkbox][data-look-mixed]) {
    background-image: var(--look-native, linear-gradient(white, white));
    background-size: 7px 2px; background-repeat: no-repeat;
  }
  :where(input[data-look-type=radio][checked]) {
    border-color: var(--look-native, #0075ff);
    background-image: var(--look-native, radial-gradient(circle, #0075ff 3px, transparent 3.5px));
  }
  :where(input[data-look-type=range]) {
    width: 129px; height: 16px; margin: 2px; padding: 0; border: 0; background-color: transparent;
    background-image: var(--look-native, radial-gradient(circle at calc(8px + (100% - 16px) * var(--look-part)) 50%, #0075ff 7.5px, transparent 8px), linear-gradient(#0075ff, #0075ff), linear-gradient(#efefef, #efefef));
    background-size: 100% 100%, var(--look-at) 6px, 100% 6px; background-position: center, left center, center;
    background-repeat: no-repeat;
  }
  :where(progress, meter) {
    width: 160px; height: 16px; background-color: var(--look-native, #efefef); background-repeat: no-repeat;
    background-image: var(--look-native, linear-gradient(#0075ff, #0075ff)); background-size: var(--look-at) 100%;
    border-radius: var(--look-native, 8px); overflow: hidden;
  }
  :where(meter) { width: 80px; background-image: var(--look-native, linear-gradient(#107c10, #107c10)); }
  :where(input[data-look-type=submit], input[data-look-type=reset], input[data-look-type=button]) {
    width: var(--look-size); padding: 1px 6px; text-align: center; color: black;
    background-color: #efefef; border: 2px outset #767676; box-sizing: border-box;
  }
  :where(input[data-look-type=file]) { width: 253px; border: 0; padding: 0; }
  :where(input[data-look-type=color]) {
    width: 50px; height: 27px; box-sizing: border-box; padding: 0; border: 1px solid #767676;
    background-color: var(--look-color);
  }
  :where(select) {
    white-space: nowrap; padding: 0 20px 0 4px;
    border: var(--look-native, 1px solid #767676); background-color: var(--look-native, #fff);
    background-repeat: no-repeat; background-position: right 4px center; background-size: 10px 10px;
    background-image: var(--look-native, url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'%3E%3Cpath d='M1.5 3.2L5 6.8l3.5-3.6' fill='none' stroke='black' stroke-width='1.8'/%3E%3C/svg%3E"));
  }
  :where(a[href]) { color: #0000ee; text-decoration: underline; }
  :where([data-look-focus]) { outline: 2px solid #101010; }
}
[data-look-placeholder] {
  color: var(--look-hide, var(--look-placeholder, #757575)) !important;
}
"#;

/// Holds the colour of an element's text. The page writes the same into a `style`.
pub const INK: &str = "--look-ink";

/// Change selectors about state into ones about the attributes the page writes, and keep what a
/// placeholder's own colour and a control's `appearance` say in custom properties.
pub fn rewrite(css: &str) -> String {
    const SELECTORS: [(&str, &str); 8] = [
        ("::placeholder", "[data-look-placeholder]"),
        ("::-webkit-input-placeholder", "[data-look-placeholder]"),
        (":placeholder-shown", "[data-look-placeholder]"),
        (":focus-visible", "[data-look-focus]"),
        (":focus-within", ":is([data-look-focus], :has([data-look-focus]))"),
        (":focus", "[data-look-focus]"),
        (":popover-open", "[data-look-open]"),
        (":modal", "[data-look-modal]"),
    ];
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len() + 256);
    // Where the text not yet copied starts, and where the scan is.
    let (mut from, mut at) = (0, 0);
    let mut depth = 0usize;
    // The depth of the placeholder rule the scan is in, and whether its selector was just read.
    let (mut placeholder, mut opening) = (None, false);
    // True where a declaration's name can start.
    let mut fresh = true;
    while at < bytes.len() {
        let rest = &css[at..];
        let step = match bytes[at] {
            b'\\' => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
            b'"' | b'\'' => string(bytes, at) - at,
            b'/' if rest.starts_with("/*") => rest.find("*/").map_or(rest.len(), |end| end + 2),
            b'u' if rest.starts_with("url(")
                && !matches!(bytes.get(at + 4), Some(b'"' | b'\'')) =>
            {
                rest.find(')').map_or(rest.len(), |end| end + 1)
            }
            b'{' => {
                depth += 1;
                if std::mem::take(&mut opening) && placeholder.is_none() {
                    placeholder = Some(depth);
                }
                fresh = true;
                at += 1;
                continue;
            }
            b'}' | b';' => {
                if bytes[at] == b'}' {
                    if placeholder == Some(depth) {
                        placeholder = None;
                    }
                    depth = depth.saturating_sub(1);
                }
                opening = false;
                fresh = true;
                at += 1;
                continue;
            }
            b':' => match SELECTORS.iter().find(|(name, _)| word(rest, name)) {
                Some((name, instead)) => {
                    out.push_str(&css[from..at]);
                    out.push_str(instead);
                    opening |= name.starts_with("::");
                    from = at + name.len();
                    name.len()
                }
                None => 1,
            },
            // The page gives an input another type to have it drawn, and keeps its own beside it.
            b'[' if word(rest, "[type") => {
                out.push_str(&css[from..at]);
                out.push_str("[data-look-type");
                from = at + 5;
                5
            }
            byte if byte.is_ascii_whitespace() => {
                at += 1;
                continue;
            }
            byte if fresh && (byte.is_ascii_alphabetic() || byte == b'-') => {
                let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '-').unwrap_or(1);
                let end = end.max(1);
                let name = &rest[..end];
                let value = rest[end..].trim_start().strip_prefix(':').map(str::trim_start);
                let instead = match (name, value) {
                    ("color", Some(_)) if placeholder.is_some() => Some("--look-placeholder"),
                    ("appearance" | "-webkit-appearance", Some(v)) if v.starts_with("none") => {
                        Some("--look-native")
                    }
                    _ => None,
                };
                if let Some(instead) = instead {
                    out.push_str(&css[from..at]);
                    out.push_str(instead);
                    from = at + end;
                }
                let changed = value.and_then(|_| {
                    let to = end_of_value(bytes, at + end);
                    let value = &css[at + end..to];
                    match name {
                        // Only whether it can be seen: the control has one opacity for all of it.
                        "opacity" if placeholder.is_some() => {
                            let amount = value.trim_start_matches([':', ' ']).trim_end_matches('%');
                            let hidden = amount.trim().parse() == Ok(0.0);
                            let hide = if hidden { "transparent" } else { "initial" };
                            Some((format!("--look-hide: {hide}"), at, to))
                        }
                        _ => still(name, value).map(|text| (text, at + end, to)),
                    }
                });
                if let Some((text, start, to)) = changed {
                    out.push_str(&css[from..start]);
                    out.push_str(&text);
                    from = to;
                    to - at
                } else {
                    end
                }
            }
            _ => rest.chars().next().map_or(1, char::len_utf8),
        };
        fresh = bytes[at] == b'/' && fresh;
        at += step;
    }
    out.push_str(&css[from..]);
    out
}

/// The value of a declaration as the painter can read it, if it has to change: nothing scrolls in a
/// picture, and it knows no spoken text for `content` and no `translate` with one length.
fn still(name: &str, value: &str) -> Option<String> {
    match name {
        "overflow" | "overflow-x" | "overflow-y" => {
            let still = value.replace("auto", "hidden").replace("scroll", "hidden");
            (still != value).then_some(still)
        }
        // It wants both lengths, where one alone is across.
        "transform" | "-webkit-transform" => {
            let mut out = String::new();
            let mut from = 0;
            for (at, name) in value.match_indices("translate(") {
                let open = at + name.len() - 1;
                let end = brackets(value, open);
                // What a variable holds can be both.
                if !flat(value, open, end).contains(',') && !value[open..end].contains("var(") {
                    out.push_str(&value[from..open]);
                    out.push('X');
                    from = open;
                }
            }
            out.push_str(&value[from..]);
            (from > 0).then_some(out)
        }
        "content" => {
            let bytes = value.as_bytes();
            let mut at = 0;
            while at < bytes.len() {
                match bytes[at] {
                    b'"' | b'\'' => at = string(bytes, at),
                    b'(' => at += value[at..].find(')')?,
                    b'/' => return Some(value[..at].trim_end().to_owned()),
                    _ => at += 1,
                }
            }
            None
        }
        // What `color` mixes is the colour around it.
        "color" => None,
        _ => inked(value),
    }
}

/// The value with the colour of the text as a variable where it is mixed, which the painter knows only
/// for colours that are written out. [`INK`] is given to each element with another colour than the one
/// around it.
fn inked(value: &str) -> Option<String> {
    const NAME: &str = "currentcolor";
    let lower = value.to_ascii_lowercase();
    let mut out = String::new();
    let mut from = 0;
    while let Some(at) = lower[from..].find("color-mix(").map(|step| from + step) {
        let end = brackets(value, at + "color-mix".len());
        out.push_str(&value[from..at]);
        let mut rest = at;
        for (step, _) in lower[at..end].match_indices(NAME) {
            out.push_str(&value[rest..at + step]);
            out.push_str("var(");
            out.push_str(INK);
            out.push(')');
            rest = at + step + NAME.len();
        }
        out.push_str(&value[rest..end]);
        from = end;
    }
    out.push_str(&value[from..]);
    (out != value).then_some(out)
}

/// What is between the brackets at `open`, and in none that are in them.
fn flat(css: &str, open: usize, end: usize) -> String {
    let mut depth = 0;
    let within = css[open..end].chars().filter(|c| {
        depth += i32::from(*c == '(') - i32::from(*c == ')');
        depth == 1
    });
    within.collect()
}

/// Where the value that starts at `at` ends.
fn end_of_value(bytes: &[u8], mut at: usize) -> usize {
    while at < bytes.len() && !matches!(bytes[at], b';' | b'}') {
        at = if matches!(bytes[at], b'"' | b'\'') { string(bytes, at) } else { at + 1 };
    }
    at
}

/// Whether `text` starts with `name` and the name ends there.
fn word(text: &str, name: &str) -> bool {
    text.strip_prefix(name).is_some_and(|rest| {
        !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '\\'))
    })
}

/// Where the brackets that open at `at` end, or the text if they are never closed.
pub(crate) fn brackets(css: &str, at: usize) -> usize {
    let bytes = css.as_bytes();
    // An address without quotes can hold anything.
    let bare = css[..at].ends_with("url") && !matches!(bytes.get(at + 1), Some(b'"' | b'\''));
    if bare {
        return css[at..].find(')').map_or(css.len(), |end| at + end + 1);
    }
    let (mut at, mut depth) = (at, 0usize);
    while at < bytes.len() {
        match bytes[at] {
            b'"' | b'\'' => {
                at = string(bytes, at);
                continue;
            }
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        at += 1;
        if depth == 0 {
            break;
        }
    }
    at
}

/// Where the string that starts at `at` ends.
pub(crate) fn string(bytes: &[u8], at: usize) -> usize {
    let mut end = at + 1;
    while end < bytes.len() && bytes[end] != bytes[at] {
        end += if bytes[end] == b'\\' { 2 } else { 1 };
    }
    let mut end = (end + 1).min(bytes.len());
    // Never inside a character.
    while end < bytes.len() && bytes[end] & 0xC0 == 0x80 {
        end += 1;
    }
    end
}

#[cfg(test)]
mod tests {
    use super::rewrite;

    #[test]
    fn placeholder_styles_move_to_the_control() {
        assert_eq!(
            rewrite(
                ".a::placeholder, .b::placeholder { color: red; opacity: 1; font-style: italic }"
            ),
            ".a[data-look-placeholder], .b[data-look-placeholder] { --look-placeholder: red; \
             --look-hide: initial; font-style: italic }"
        );
        assert_eq!(
            rewrite("i::placeholder{opacity:0}i{opacity:0}"),
            "i[data-look-placeholder]{--look-hide: transparent}i{opacity:0}"
        );
        // Nested as Tailwind writes it, and only the colour of the placeholder.
        assert_eq!(
            rewrite(
                r".p\:x{&::placeholder{color:red;@supports (color:lab(0 0 0)){color:blue}}color:tan}"
            ),
            r".p\:x{&[data-look-placeholder]{--look-placeholder:red;@supports (color:lab(0 0 0)){--look-placeholder:blue}}color:tan}"
        );
    }

    #[test]
    fn focus_and_appearance() {
        assert_eq!(rewrite("a:focus-visible{outline:1px}"), "a[data-look-focus]{outline:1px}");
        assert_eq!(rewrite("a:not(:focus){b:c}"), "a:not([data-look-focus]){b:c}");
        assert_eq!(rewrite("input[type=submit]{a:b}"), "input[data-look-type=submit]{a:b}");
        assert_eq!(rewrite("i{appearance:none}"), "i{--look-native:none}");
        assert_eq!(rewrite("a{overflow:auto;color:red}"), "a{overflow:hidden;color:red}");
        assert_eq!(rewrite("a{overflow: visible scroll}"), "a{overflow: visible hidden}");
        assert_eq!(rewrite("a{content:'/' / '';top:0}"), "a{content:'/';top:0}");
        assert_eq!(
            rewrite(
                "a{transform:rotate(9deg) translate(146%) translate(calc(1px + min(2px, 3px))) translate(1px, 2px)}"
            ),
            "a{transform:rotate(9deg) translateX(146%) translateX(calc(1px + min(2px, 3px))) translate(1px, 2px)}"
        );
        assert_eq!(
            rewrite("a{transform:translate(var(--at))}"),
            "a{transform:translate(var(--at))}"
        );
        assert_eq!(
            rewrite(
                "a{--x:color-mix(in srgb,CurrentColor 9%,red) currentColor;color:color-mix(in srgb,currentColor,red)}"
            ),
            "a{--x:color-mix(in srgb,var(--look-ink) 9%,red) currentColor;color:color-mix(in srgb,currentColor,red)}"
        );
        assert_eq!(rewrite("i{appearance:auto}"), "i{appearance:auto}");
    }

    #[test]
    fn everything_else_stays_as_written() {
        for css in [
            r".group\:focus\:ring{a:b}",
            r#"a::before{content:":focus é\"::placeholder"}"#,
            "/* :focus */ a{background:url(data:image/svg+xml,:focus;{)}",
            "a:hover::after{color:red}",
            ".focus-visible{color:red}",
            "a{content:'open",
            "é{x:'\\é'}\\",
            "/* open",
            "url(",
        ] {
            assert_eq!(rewrite(css), css);
        }
    }
}
