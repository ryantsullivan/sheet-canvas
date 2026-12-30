//! Emoji in a text. One can be made of several characters, and a font draws those as one picture only when it
//! gets them alone and together.

use std::{borrow::Cow, ops::Range};

use resvg::usvg::FontData;

/// What joins characters into one emoji, or changes the one before it.
pub(crate) fn joins(letter: char) -> bool {
    matches!(letter,
        '\u{200d}' | '\u{20e3}' | '\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}')
}

/// Whether a character is a picture without being asked to be one.
fn is_picture(letter: char) -> bool {
    matches!(letter,
        '\u{1f000}'..='\u{1faff}' | '\u{231a}'..='\u{231b}' | '\u{23e9}'..='\u{23ec}' | '\u{23f0}' | '\u{23f3}'
        | '\u{25fd}'..='\u{25fe}' | '\u{2614}'..='\u{2615}' | '\u{2648}'..='\u{2653}' | '\u{267f}' | '\u{2693}'
        | '\u{26a1}' | '\u{26aa}'..='\u{26ab}' | '\u{26bd}'..='\u{26be}' | '\u{26c4}'..='\u{26c5}' | '\u{26ce}'
        | '\u{26d4}' | '\u{26ea}' | '\u{26f2}'..='\u{26f3}' | '\u{26f5}' | '\u{26fa}' | '\u{26fd}' | '\u{2705}'
        | '\u{270a}'..='\u{270b}' | '\u{2728}' | '\u{274c}' | '\u{274e}' | '\u{2753}'..='\u{2755}' | '\u{2757}'
        | '\u{2795}'..='\u{2797}' | '\u{27b0}' | '\u{27bf}' | '\u{2b1b}'..='\u{2b1c}' | '\u{2b50}' | '\u{2b55}')
}

/// Where the emoji of a text are, each with all the characters that it is made of.
pub fn emoji(text: &str) -> Vec<Range<usize>> {
    let letters: Vec<(usize, char)> = text.char_indices().collect();
    let flag = |at: usize| {
        letters.get(at).is_some_and(|(_, letter)| matches!(letter, '\u{1f1e6}'..='\u{1f1ff}'))
    };
    let mut out = Vec::new();
    let mut at = 0;
    while at < letters.len() {
        let start = at;
        at += if flag(at) && flag(at + 1) { 2 } else { 1 };
        // A character that only joins has nothing before it to join.
        while !joins(letters[start].1)
            && at < letters.len()
            && (joins(letters[at].1) || letters[at - 1].1 == '\u{200d}')
        {
            at += 1;
        }
        let asked = letters[start + 1..at]
            .iter()
            .any(|(_, letter)| matches!(letter, '\u{fe0f}' | '\u{20e3}'));
        if is_picture(letters[start].1) || asked {
            out.push(letters[start].0..letters.get(at).map_or(text.len(), |(end, _)| *end));
        }
    }
    out
}

/// Characters that stand in for emoji in a drawing, one for each. Nobody writes with them, and like an emoji
/// they have no direction of their own in a line.
pub(crate) const STAND_INS: Range<u32> = 0x1fb00..0x1fbf0;

/// A drawing in which one character stands in for every emoji that `stand_in` has one for, in the font it
/// names. `usvg` loses count where a font makes one picture of several characters.
pub(crate) fn replaced(
    svg: &str,
    stand_in: impl Fn(&str) -> Option<(char, String)>,
) -> Cow<'_, str> {
    if !svg.chars().any(|letter| is_picture(letter) || matches!(letter, '\u{fe0f}' | '\u{20e3}')) {
        return svg.into();
    }
    let mut out = String::with_capacity(svg.len() + 256);
    let mut in_text = false;
    // Each piece is a tag, and the words up to the next one.
    for piece in svg.split_inclusive('>').flat_map(|piece| {
        let tag = piece.find('<').unwrap_or(piece.len());
        [&piece[..tag], &piece[tag..]]
    }) {
        if piece.starts_with('<') || !in_text {
            in_text = match piece {
                _ if piece.starts_with("<text") => {
                    !piece.ends_with("/>") || piece.starts_with("<textPath")
                }
                _ if piece.starts_with("</text>") => false,
                _ => in_text,
            };
            out.push_str(piece);
            continue;
        }
        let mut from = 0;
        for Range { start, end } in emoji(piece) {
            out.push_str(&piece[from..start]);
            match stand_in(&piece[start..end]) {
                Some((letter, font)) => {
                    out.push_str(&format!("<tspan font-family=\"{font}\">{letter}</tspan>"));
                }
                None => out.push_str(&piece[start..end]),
            }
            from = end;
        }
        out.push_str(&piece[from..]);
    }
    out.into()
}

/// The picture that a font has for an emoji, when it has one for all of it.
pub(crate) fn picture(font: &FontData, emoji: &str) -> Option<u32> {
    let font = skrifa::Font::new(font.data.clone(), font.index)?;
    let mut buffer = harfrust::Buffer::new();
    buffer.push_str(emoji);
    buffer.guess_segment_properties();
    let shaper = harfrust::ShaperFont::new(&font);
    harfrust::shape(&shaper, &mut buffer, harfrust::ShapeOptions::new()).ok()?;
    let wide = buffer.glyph_positions().iter().map(|at| at.x_advance != 0);
    let mut shown = buffer.glyph_infos().iter().zip(wide).filter(|(_, wide)| *wide);
    let (glyph, _) = shown.next()?;
    (shown.next().is_none() && glyph.glyph_id != 0).then_some(glyph.glyph_id)
}

/// The font with this one character, which shows that picture.
pub(crate) fn font_of(font: &[u8], letter: char, picture: u32) -> Option<Vec<u8>> {
    let count = usize::from(u16::from_be_bytes(font.get(4..6)?.try_into().ok()?));
    // A table is found by its tag, the sum of its bytes, where it begins and how long it is.
    let entry =
        (0..count).map(|n| 12 + n * 16).find(|&at| font.get(at..at + 4) == Some(b"cmap"))?;
    let mut table: Vec<u8> =
        [0u16, 1, 3, 10, 0, 12, 12, 0].iter().flat_map(|n| n.to_be_bytes()).collect();
    let letter = u32::from(letter);
    table.extend([28, 0, 1, letter, letter, picture].iter().flat_map(|n| n.to_be_bytes()));
    let mut out = font.to_vec();
    out.resize(out.len().next_multiple_of(4), 0);
    let place = [u32::try_from(out.len()).ok()?, u32::try_from(table.len()).ok()?];
    out[entry + 8..entry + 12].copy_from_slice(&place[0].to_be_bytes());
    out[entry + 12..entry + 16].copy_from_slice(&place[1].to_be_bytes());
    out.extend(table);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_are_found_whole() {
        let text = "a👩‍🚀b🇫🇷🇩🇪 ❤️ ❤ 5 5️⃣ 👍🏽";
        let found: Vec<_> = emoji(text).into_iter().map(|at| &text[at]).collect();
        assert_eq!(found, ["👩‍🚀", "🇫🇷", "🇩🇪", "❤️", "5️⃣", "👍🏽"]);
        assert!(emoji("\u{200d}\u{fe0f} plain").is_empty());
    }

    #[test]
    fn one_character_stands_in_for_an_emoji() {
        let svg =
            r#"<svg><title>🎉</title><text x="1">Go 🎉 <tspan>🎉</tspan></text><text/>🎉</svg>"#;
        assert_eq!(
            replaced(svg, |_| Some(('*', "one".into()))),
            r#"<svg><title>🎉</title><text x="1">Go <tspan font-family="one">*</tspan> <tspan><tspan font-family="one">*</tspan></tspan></text><text/>🎉</svg>"#
        );
        assert_eq!(replaced(svg, |_| None), svg);
        assert!(matches!(replaced("<svg><text>Go</text></svg>", |_| None), Cow::Borrowed(_)));
    }
}
