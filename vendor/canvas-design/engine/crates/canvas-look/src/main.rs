//! Draws one artboard from a file, for working on this crate: `canvas-look artboard.json out.png`,
//! where the file holds an [`Artboard`](canvas_look::Artboard) with its images in base64.

use canvas_look::{Artboard, Renderer, run_if_child};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    run_if_child();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, to] = args.as_slice() else {
        return Err("Usage: canvas-look artboard.json out.png".into());
    };
    let artboard: Artboard = serde_json::from_slice(&std::fs::read(from)?)?;
    let picture = Renderer::default().draw(&artboard)?;
    std::fs::write(to, &picture.png)?;
    for note in picture.errors.iter().chain(&picture.missing) {
        eprintln!("{note}");
    }
    Ok(())
}
