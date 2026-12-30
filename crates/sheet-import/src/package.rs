//! The parts of an Excel file, and how they name one another.

use std::io::{Cursor, Read};

use zip::ZipArchive;

use crate::Unreadable;
use crate::xml::{Node, tree};

/// How much all the parts of a file may unpack to. A small file can be made to fill any memory.
const MOST: u64 = 1 << 29;

pub struct Package<'a> {
    zip: ZipArchive<Cursor<&'a [u8]>>,
    left: u64,
    pub names: Vec<String>,
}

/// A relationship: another part, or a place outside the file.
#[derive(Clone, Debug)]
pub struct Link {
    pub id: String,
    /// The last word of its type, such as `table`.
    pub kind: String,
    /// The part's name, or the address of something outside.
    pub target: String,
    pub outside: bool,
}

impl<'a> Package<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self, Unreadable> {
        // Old workbooks and encrypted ones are both in this older container.
        if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
            let locked: Vec<u8> = "EncryptedPackage".bytes().flat_map(|b| [b, 0]).collect();
            let is_locked = bytes.windows(locked.len()).any(|part| part == locked);
            return Err(if is_locked { Unreadable::Locked } else { Unreadable::Old });
        }
        let zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| Unreadable::NotExcel)?;
        let names: Vec<String> =
            zip.file_names().map(|name| name.unwrap_or_default().replace('\\', "/")).collect();
        if names.iter().any(|name| name.eq_ignore_ascii_case("xl/workbook.bin")) {
            return Err(Unreadable::Binary);
        }
        Ok(Self { zip, left: MOST, names })
    }

    /// The text of a part, or nothing when it is not there.
    pub fn text(&mut self, name: &str) -> Result<Option<String>, Unreadable> {
        let found = self.names.iter().position(|own| own.eq_ignore_ascii_case(name));
        let Some(index) = found else { return Ok(None) };
        let part = self.zip.by_index(index);
        let part = part.map_err(|e| Unreadable::Broken(format!("{name}: {e}")))?;
        let mut bytes = Vec::new();
        let read = part.take(self.left + 1).read_to_end(&mut bytes);
        read.map_err(|e| Unreadable::Broken(format!("{name}: {e}")))?;
        self.left = self.left.checked_sub(bytes.len() as u64).ok_or(Unreadable::TooLarge)?;
        text(bytes).map(Some).ok_or_else(|| Unreadable::Broken(format!("{name} is not text")))
    }

    pub fn tree(&mut self, name: &str) -> Result<Option<Node>, Unreadable> {
        let Some(text) = self.text(name)? else { return Ok(None) };
        let read = tree(&text);
        read.map(Some).map_err(|why| match why {
            Unreadable::Broken(why) => Unreadable::Broken(format!("{name}: {why}")),
            other => other,
        })
    }

    /// A part that the workbook can do without. A broken one counts as not there.
    pub fn spare(&mut self, name: &str) -> Option<Node> {
        self.tree(name).ok().flatten()
    }

    /// What a part points at.
    pub fn links(&mut self, part: &str) -> Vec<Link> {
        let (folder, file) = part.rsplit_once('/').unwrap_or(("", part));
        let slash = if folder.is_empty() { "" } else { "/" };
        let Some(rels) = self.spare(&format!("{folder}{slash}_rels/{file}.rels")) else {
            return Vec::new();
        };
        let link = |node: &Node| {
            let target = node.attr("Target")?;
            let outside = node.attr("TargetMode") == Some("External");
            Some(Link {
                id: node.attr("Id")?.to_string(),
                kind: node.attr("Type")?.rsplit('/').next()?.to_string(),
                target: if outside { target.to_string() } else { resolved(folder, target) },
                outside,
            })
        };
        rels.all("Relationship").filter_map(link).collect()
    }
}

fn text(bytes: Vec<u8>) -> Option<String> {
    let wide = |of: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..].as_chunks::<2>().0.iter().map(|b| of(*b)).collect();
        String::from_utf16(&units).ok()
    };
    match bytes.as_slice() {
        [0xFF, 0xFE, ..] => wide(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => wide(u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec()).ok(),
        _ => String::from_utf8(bytes).ok(),
    }
}

/// The part that a target names, seen from a folder.
fn resolved(folder: &str, target: &str) -> String {
    let target = target.replace('\\', "/");
    if let Some(whole) = target.strip_prefix('/') {
        return whole.to_string();
    }
    let mut path: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => _ = path.pop(),
            part => path.push(part),
        }
    }
    path.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_are_found_from_their_folder() {
        assert_eq!(resolved("xl/worksheets", "../tables/table1.xml"), "xl/tables/table1.xml");
        assert_eq!(resolved("xl", "worksheets/sheet1.xml"), "xl/worksheets/sheet1.xml");
        assert_eq!(resolved("xl", "/xl/styles.xml"), "xl/styles.xml");
    }
}
