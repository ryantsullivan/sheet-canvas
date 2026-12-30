//! What the AI is called where a person reads it. The page has the same in `src/ai.ts`, and a test there
//! holds the two together. "Claude Code" is the app that a canvas runs in, and keeps its name.

/// Its name, as the author of a comment or a suggestion.
pub const AI: &str = "AI";
/// The same inside a sentence.
pub const THE_AI: &str = "the AI";
/// What a person types in a comment to ask it, and what files from before may have in its place.
pub const TAGS: [&str; 2] = ["@ai", "@claude"];

/// Whether a comment asks the AI: one of its tags as a word of its own, in any case. In an address or the name of
/// a package, such as `@ai/kit`, `@ai-kit` and `@ai.example`, it is none.
pub fn asks_ai(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let has = |tag: &str| {
        lower.match_indices(tag).any(|(at, found)| {
            let after = &lower[at + found.len()..];
            let after = after.strip_prefix(['/', '.', '-']).unwrap_or(after);
            !word(lower[..at].chars().next_back()) && !word(after.chars().next())
        })
    };
    TAGS.into_iter().any(has)
}

/// The author to show for something the AI made, also when its file has the name from before.
pub fn ai_name(name: &str) -> &str {
    if name.is_empty() || name == "Claude" { AI } else { name }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tag_is_a_word_of_its_own() {
        for asks in [
            "@ai",
            "Nice, @AI.",
            "(@ai)",
            "@ai: shorter?",
            "@claude",
            "Nice, @Claude.",
            "@ai. Shorter?",
            "@ai - shorter",
            "Ada/@ai",
        ] {
            assert!(asks_ai(asks), "{asks}");
        }
        for does_not in [
            "me@ai.example",
            "@aide",
            "@air",
            "ai",
            "@claudette",
            "é@ai",
            "@ai_team",
            "@ai/kit",
            "@ai-kit",
            "@ai.example",
            "@claude/kit",
        ] {
            assert!(!asks_ai(does_not), "{does_not}");
        }
    }
}
