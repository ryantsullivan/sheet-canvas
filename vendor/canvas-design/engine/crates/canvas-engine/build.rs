//! Carries the built home page (`home/`, made by `pnpm home`) in the engine, so no plugin has to build it.

use std::path::{Path, PathBuf};

fn main() {
    let from = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("home");
    println!("cargo:rerun-if-changed={}", from.display());
    let mut files = Vec::new();
    let mut left = vec![from.clone()];
    while let Some(path) = left.pop() {
        if path.is_dir() {
            left.extend(std::fs::read_dir(&path).unwrap().map(|entry| entry.unwrap().path()));
        } else if path.is_file() {
            files.push(path);
        }
    }
    files.sort();
    let one = |file: &PathBuf| {
        let name = file.strip_prefix(&from).unwrap().to_str().unwrap().replace('\\', "/");
        format!("({name:?}, include_bytes!({:?}) as &[u8]),\n", file.to_str().unwrap())
    };
    let list: String = files.iter().map(one).collect();
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("home_page.rs");
    std::fs::write(out, format!("&[\n{list}]")).unwrap();
}
