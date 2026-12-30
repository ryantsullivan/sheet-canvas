//! The fonts of this machine, for characters that no font here has, such as Chinese or Arabic. A page
//! falls back to them too, so the picture is as close to it as this machine can be.

use std::{collections::HashSet, path::PathBuf, sync::OnceLock};

use fontdb::{Database, FaceInfo, Source, Style, Weight};

/// The most fonts one picture borrows. Each has to be read again for it.
const MOST: usize = 6;

/// The files that have the most of `characters` between them. It is empty when none has any.
pub(crate) fn fonts_with(characters: &[char]) -> Vec<PathBuf> {
    static MACHINE: OnceLock<Database> = OnceLock::new();
    let machine = MACHINE.get_or_init(|| {
        let mut machine = Database::new();
        machine.load_system_fonts();
        machine
    });
    let mut wanted: HashSet<char> = characters.iter().copied().collect();
    let mut found: Vec<PathBuf> = Vec::new();
    while found.len() < MOST && !wanted.is_empty() {
        let best = machine
            .faces()
            .filter(|face| face.style == Style::Normal && face.weight == Weight::NORMAL)
            .filter_map(|face| Some((face, path(face)?, has(machine, face, &wanted))))
            .filter(|(_, path, has)| !has.is_empty() && !found.contains(path))
            .max_by_key(|(face, _, has)| (!coarse(face), has.len(), plain(face)));
        let Some((face, path, has)) = best else { break };
        wanted.retain(|character| !has.contains(character));
        found.push(path);
        // Its bold letters, when they are a file of their own.
        let bold = machine.faces().find(|other| {
            let same = other.families.first() == face.families.first();
            same && other.weight == Weight::BOLD && other.style == Style::Normal
        });
        found.extend(bold.and_then(self::path).filter(|path| !found.contains(path)));
    }
    found
}

/// Whether it is only for when nothing else is there: it has nearly every character, made of squares.
fn coarse(face: &FaceInfo) -> bool {
    let last = |(name, _): &(String, _)| name.contains("Unifont") || name.contains("Last");
    face.families.first().is_some_and(last)
}

/// Whether it goes with letters without serifs, which is what a design falls back to here.
fn plain(face: &FaceInfo) -> bool {
    let sans = |(name, _): &(String, _)| name.contains("Sans") || name.contains("Gothic");
    !face.monospaced && face.families.first().is_some_and(sans)
}

fn path(face: &FaceInfo) -> Option<PathBuf> {
    match &face.source {
        Source::File(path) | Source::SharedFile(path, _) => Some(path.clone()),
        Source::Binary(_) => None,
    }
}

fn has(machine: &Database, face: &FaceInfo, wanted: &HashSet<char>) -> HashSet<char> {
    let read = |data: &[u8], index| {
        let face = ttf_parser::Face::parse(data, index).ok()?;
        Some(wanted.iter().copied().filter(|&it| face.glyph_index(it).is_some()).collect())
    };
    machine.with_face_data(face.id, read).flatten().unwrap_or_default()
}
