//! The child process a design runs in.

use std::io::{Read, Write};

use crate::{Artboard, LookError, Picture, broken, limit, page};

pub(crate) const ARG: &str = "--draw-artboard";

/// The JavaScript engine calls itself for callbacks, and designs nest them deeply.
const STACK: usize = 256 << 20;

/// Draw a picture and exit, if this process was started to do that. Call it first in `main`, before
/// starting threads or reading arguments.
pub fn run_if_child() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(ARG) {
        return;
    }
    let memory = args.next().and_then(|text| text.parse().ok());
    let answer = draw(memory);
    let text = serde_json::to_vec(&answer).unwrap_or_default();
    let sent = std::io::stdout().write_all(&text);
    std::process::exit(i32::from(sent.is_err()));
}

fn draw(memory: Option<u64>) -> Result<Picture, LookError> {
    limit::in_child(memory).map_err(broken)?;
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).map_err(broken)?;
    let artboard: Artboard = serde_json::from_slice(&input).map_err(broken)?;
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || page::draw(&artboard))
        .map_err(broken)?
        .join()
        .unwrap_or(Err(LookError::Stopped))
}
