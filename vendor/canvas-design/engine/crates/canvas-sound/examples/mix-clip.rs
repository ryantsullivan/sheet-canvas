//! Mix the sounds of a clip folder's `clip.json` to a WAV file, to listen to:
//! `cargo run --release -p canvas-sound --example mix-clip -- <clip folder> <out.wav>`.
//! It knows no timelines, so a sound that belongs to an element starts with its scene.

use std::time::Instant;

use canvas_sound::{Folder, Scene, Timing, loudness, mix, true_peak};
use serde_json::Value;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, folder, out] = &args[..] else { panic!("name a clip folder and a file to write") };
    let json = std::fs::read(format!("{folder}/clip.json")).expect("a clip.json");
    let clip: Value = serde_json::from_slice(&json).expect("a clip.json that is JSON");
    let fps = clip["fps"].as_u64().unwrap_or(30) as u32;
    let mut start = 0;
    let scenes = clip["scenes"].as_array().into_iter().flatten().map(|scene| {
        let frames = (scene["seconds"].as_f64().unwrap_or(0.0) * f64::from(fps)).round() as u64;
        start += frames;
        let id = scene["id"].as_str().unwrap_or_default().to_owned();
        Scene { id, start: start - frames, frames }
    });
    let timing =
        Timing { fps, scenes: scenes.collect(), hidden: Vec::new(), moment: &|_, _, _| Some(0.0) };
    let cues = clip["audio"].as_array().cloned().unwrap_or_default();
    let files = Folder::new(folder);
    let began = Instant::now();
    let mixed = mix(&cues, &timing, &mut |src| files.read(src));
    let took = began.elapsed();
    for problem in mixed.problems {
        println!("{}: {}", problem.cue, problem.message);
    }
    let Some(track) = mixed.track else { return println!("Nothing sounds.") };
    println!(
        "{:.2} seconds of sound in {took:.2?}, {:.1} LUFS, highest point {:.2}",
        track.samples.len() as f64 / f64::from(canvas_sound::RATE),
        loudness(&track.samples).unwrap_or(f64::NEG_INFINITY),
        true_peak(&track.samples)
    );
    std::fs::write(out, track.to_wav()).expect("a file that can be written");
}
