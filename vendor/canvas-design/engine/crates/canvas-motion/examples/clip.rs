//! Renders the clip in `tests/clip`, 40 seconds at 1080p, and says how long it took:
//! `cargo run --release --example clip out.mp4 [fps]`. The name of the file says its format:
//! mp4, webm, mov, gif, or json for Lottie.

#[path = "../tests/support/mod.rs"]
mod support;

use std::time::{Duration, Instant};

use canvas_motion::{Ffmpeg, Format, Frames, Lottie, Renderer, run_if_child};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    run_if_child();
    let to = std::env::args().nth(1).ok_or("Name a file to write.")?;
    let fps = std::env::args().nth(2).map_or(Ok(30), |fps| fps.parse())?;
    if to.ends_with(".json") {
        return lottie(&to, fps);
    }
    let ffmpeg = Ffmpeg::find().ok_or("There is no ffmpeg on this machine.")?;
    let renderer = Renderer::default();
    let began = Instant::now();
    let format = match to.rsplit('.').next() {
        Some("webm") => Format::WebM,
        Some("mov") => Format::Mov,
        Some("gif") => Format::Gif,
        _ => Format::Mp4,
    };
    // A GIF is smaller than the others, or it would be too large to send.
    let (scale, size) = match format {
        Format::Gif => (0.5, (960, 540)),
        _ => (1.0, (1920, 1080)),
    };
    let mut video = ffmpeg.video(format, to.as_ref(), size, fps, None, false)?;
    let (mut count, mut encoding) = (0, Duration::ZERO);
    for name in support::SCENES {
        let (scene, start) = (support::clip(name), Instant::now());
        let frames = Frames { scale, ..Frames::of(&scene, fps) };
        video.cut(|| false)?;
        let notes = renderer.draw(&scene, &frames, |frame| {
            let start = Instant::now();
            count += 1;
            video.add(&frame)?;
            encoding += start.elapsed();
            Ok(())
        })?;
        println!("{name}: {:.1} s {notes:?}", start.elapsed().as_secs_f32());
    }
    let drawn = began.elapsed().as_secs_f32();
    video.finish()?;
    println!("Drawn in {drawn:.1} s.");
    println!(
        "{count} frames in {:.1} s with {} processes, of which {:.1} s waiting for ffmpeg.",
        began.elapsed().as_secs_f32(),
        renderer.workers,
        encoding.as_secs_f32()
    );
    Ok(())
}

fn lottie(to: &str, fps: u32) -> Result<(), Box<dyn std::error::Error>> {
    let began = Instant::now();
    let mut lottie = Lottie::new("Clip", (1920, 1080), fps);
    for name in support::SCENES {
        let scene = support::clip(name);
        let frames = Frames::of(&scene, fps).range;
        lottie.add(&Renderer::default(), &scene, frames, || Ok(()))?;
    }
    println!("Left out: {:?}", lottie.problems());
    std::fs::write(to, lottie.finish().to_string())?;
    println!("Written in {:.1} s.", began.elapsed().as_secs_f32());
    Ok(())
}
