//! Draws one scene from a file, for working on this crate: `canvas-motion scene.json 45 out.png` draws
//! frame 45, where the file holds a [`Scene`](canvas_motion::Scene) with its files in base64.

use canvas_motion::{Renderer, Scene, run_if_child};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    run_if_child();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, frame, to] = args.as_slice() else {
        return Err("Usage: canvas-motion scene.json frame out.png".into());
    };
    let scene: Scene = serde_json::from_slice(&std::fs::read(from)?)?;
    let (png, notes) = Renderer::default().still(&scene, 30, frame.parse()?, 1.0)?;
    std::fs::write(to, png)?;
    eprintln!("{notes:?}");
    Ok(())
}
