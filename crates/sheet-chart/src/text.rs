//! How wide text is, so labels are left out or shortened before they collide.
//!
//! Widths are those of Inter, which the neutral kit draws in. Another kit's font may be a little
//! wider, so every measure has some slack.

const COUNT: usize = 201;
const MORE: &str = "–—‘’“”•…€−";
/// Room for a font that is wider than Inter.
const SLACK: f64 = 1.04;
/// A character without a width here. Scripts with square characters need a whole em.
const OTHER: u16 = 640;
const SQUARE: u16 = 1000;

// Thousandths of an em: U+0020 to U+007E, U+00A0 to U+00FF, then `MORE`.
#[rustfmt::skip]
const REGULAR: [u16; COUNT] = [
    281, 288, 466, 633, 642, 982, 644, 300, 365, 365, 501, 662, 288, 460, 288, 360, 631, 407, 610,
    618, 646, 593, 620, 566, 619, 620, 288, 302, 662, 662, 662, 511, 966, 690, 654, 730, 722, 601,
    590, 746, 743, 269, 571, 672, 565, 903, 753, 765, 639, 765, 644, 642, 646, 744, 690, 985, 682,
    679, 629, 365, 360, 365, 471, 456, 323, 562, 612, 571, 612, 583, 370, 613, 591, 242, 242, 549,
    242, 876, 591, 600, 612, 612, 376, 528, 327, 591, 562, 818, 546, 562, 552, 426, 333, 426, 662,
    281, 288, 571, 611, 725, 550, 270, 568, 591, 914, 454, 583, 662, 600, 666, 478, 456, 662, 442,
    446, 323, 586, 603, 288, 268, 304, 482, 583, 802, 847, 882, 511, 690, 690, 690, 690, 690, 690,
    994, 730, 601, 601, 601, 601, 269, 269, 269, 269, 735, 753, 765, 765, 765, 765, 765, 662, 765,
    744, 744, 744, 744, 679, 636, 616, 562, 562, 562, 562, 562, 562, 917, 571, 583, 583, 583, 583,
    242, 242, 242, 242, 583, 591, 600, 600, 600, 600, 600, 662, 600, 591, 591, 591, 591, 562, 612,
    562, 500, 1000, 261, 261, 440, 440, 562, 864, 667, 662,
];
#[rustfmt::skip]
const BOLD: [u16; COUNT] = [
    237, 338, 552, 649, 655, 1016, 672, 339, 377, 377, 559, 679, 334, 468, 334, 388, 674, 431,
    630, 646, 676, 622, 649, 582, 651, 649, 334, 343, 679, 679, 679, 560, 1016, 747, 662, 740,
    722, 607, 587, 750, 747, 281, 584, 719, 565, 932, 762, 771, 648, 777, 657, 655, 667, 732, 747,
    1038, 738, 731, 664, 377, 388, 377, 487, 476, 365, 581, 630, 588, 630, 596, 398, 632, 623,
    271, 271, 580, 271, 913, 623, 613, 630, 630, 407, 560, 366, 623, 600, 850, 580, 602, 573, 469,
    372, 469, 679, 237, 338, 588, 639, 762, 570, 339, 568, 623, 914, 464, 660, 679, 600, 662, 439,
    459, 679, 460, 472, 365, 628, 599, 334, 364, 333, 490, 660, 846, 881, 920, 560, 747, 747, 747,
    747, 747, 747, 1022, 740, 607, 607, 607, 607, 281, 281, 281, 281, 760, 762, 771, 771, 771,
    771, 771, 679, 771, 732, 732, 732, 732, 731, 669, 657, 581, 581, 581, 581, 581, 581, 910, 588,
    596, 596, 596, 596, 271, 271, 271, 271, 599, 623, 613, 613, 613, 613, 613, 679, 613, 623, 623,
    623, 623, 602, 630, 602, 500, 1000, 311, 311, 540, 532, 474, 1002, 685, 679,
];

/// The width of one line of text at a size, in the size's unit.
pub fn width(text: &str, size: f64, bold: bool) -> f64 {
    let table = if bold { &BOLD } else { &REGULAR };
    let em = |c: char| match c {
        ' '..='~' => table[c as usize - 0x20],
        '\u{a0}'..='\u{ff}' => table[c as usize - 0xa0 + 95],
        '\u{1100}'.. if !('\u{2000}'..'\u{2e80}').contains(&c) => SQUARE,
        _ => MORE.chars().position(|m| m == c).map_or(OTHER, |at| table[at + 191]),
    };
    text.chars().map(|c| f64::from(em(c))).sum::<f64>() / 1000.0 * size * SLACK
}

/// The text, shortened with an ellipsis when it is wider than `room`.
pub fn shorten(text: &str, size: f64, bold: bool, room: f64) -> String {
    // Room that was made for this very text can come out a hair short of it.
    if width(text, size, bold) <= room + 0.01 {
        return text.to_string();
    }
    let mut kept = String::new();
    for c in text.chars() {
        kept.push(c);
        if width(&kept, size, bold) + width("…", size, bold) > room {
            kept.pop();
            break;
        }
    }
    let kept = kept.trim_end();
    if kept.is_empty() { String::new() } else { format!("{kept}…") }
}

/// Breaks text at its spaces into at most `lines` lines. What is left over is cut with an ellipsis.
pub fn wrap(text: &str, size: f64, bold: bool, room: f64, lines: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let full = out.len() == lines;
        match out.last_mut() {
            Some(line) if width(&format!("{line} {word}"), size, bold) <= room => {
                line.push(' ');
                line.push_str(word);
            }
            Some(line) if full => {
                line.push(' ');
                line.push_str(word);
            }
            _ => out.push(word.to_string()),
        }
    }
    out.into_iter().map(|line| shorten(&line, size, bold, room)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_shortened_and_wrapped_to_its_room() {
        assert!(width("Revenue", 12.0, true) > width("Revenue", 12.0, false));
        assert_eq!(shorten("Harbour Street", 12.0, false, 200.0), "Harbour Street");
        let short = shorten("Harbour Street", 12.0, false, 50.0);
        let word = width("Harbour", 12.0, false);
        assert_eq!(shorten("Harbour", 12.0, false, 100.1 + word - 100.1), "Harbour");
        assert!(short.ends_with('…') && width(&short, 12.0, false) <= 50.0, "{short}");
        assert_eq!(shorten("Harbour", 12.0, false, 4.0), "");
        assert_eq!(wrap("Harbour Street", 12.0, false, 60.0, 2), ["Harbour", "Street"]);
        assert_eq!(wrap("One two three four", 12.0, false, 40.0, 2).len(), 2);
    }
}
