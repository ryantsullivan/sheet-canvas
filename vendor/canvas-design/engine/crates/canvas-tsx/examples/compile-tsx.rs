//! Compile one TSX file and print the result as JSON, or the problems as text:
//! `compile-tsx path/to/file.tsx`.

use canvas_tsx::{CompileOptions, compile};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("Name a TSX file to compile.")?;
    let source = std::fs::read_to_string(&path)?;
    match compile(&path, &source, &CompileOptions::default()) {
        Ok(compiled) => println!("{}", serde_json::to_string_pretty(&compiled)?),
        Err(problems) => {
            eprintln!("{problems}");
            std::process::exit(1);
        }
    }
    Ok(())
}
