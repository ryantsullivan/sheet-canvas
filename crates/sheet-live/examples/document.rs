//! Writes the live document of a workbook's folder to a file, as a page gets it from the server. The
//! demos and their tests start from it: `document examples/harbour-kayaks.sheet out/kayaks.bin`.

use std::path::Path;

use sheet_live::{Files, Wire, wire};
use sheet_model::cells::SheetCells;
use yrs::{Doc, ReadTxn, StateVector, Transact};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(from), Some(to)) = (args.next(), args.next()) else {
        return Err("Give the workbook's folder and the file to write.".into());
    };
    let root = Path::new(&from);
    let mut files = Files {
        book: serde_json::from_str(&std::fs::read_to_string(root.join("workbook.json"))?)?,
        sheets: Default::default(),
        parts: Default::default(),
    };
    for folder in std::fs::read_dir(root)? {
        let folder = folder?;
        if !folder.file_type()?.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(folder.path())? {
            let path = file?.path();
            let text = std::fs::read_to_string(&path)?;
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            match name.strip_suffix(".cells") {
                Some(id) => {
                    files.sheets.insert(id.into(), SheetCells::read(&text).0);
                }
                None => {
                    let part = format!("{}/{name}", folder.file_name().to_string_lossy());
                    files.parts.insert(part, serde_json::from_str(&text)?);
                }
            }
        }
    }
    let doc = Doc::new();
    wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
    let update = doc.transact().encode_state_as_update_v1(&StateVector::default());
    if let Some(folder) = Path::new(&to).parent() {
        std::fs::create_dir_all(folder)?;
    }
    Ok(std::fs::write(to, update)?)
}
