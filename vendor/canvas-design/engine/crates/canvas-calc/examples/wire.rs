//! Answers JSON requests, one a line, on stdin. `scripts/calc-parity.mjs` compares its answers with
//! those of the WebAssembly build.

use std::io::{BufRead as _, Write as _};

fn main() -> std::io::Result<()> {
    let mut session = canvas_calc::wire::Session::default();
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        writeln!(out, "{}", session.answer(&line?))?;
    }
    Ok(())
}
