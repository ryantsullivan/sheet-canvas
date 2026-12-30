//! Each fixture is a beep that starts half a second in, made by `fixtures/make.sh`.

use std::path::Path;

use canvas_sound::{Folder, Samples, read};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

fn beep(name: &str) -> Samples {
    read(&Path::new(FIXTURES).join(name)).unwrap_or_else(|e| panic!("{name} {e}"))
}

/// An Opus packet of silence. One that starts with 0xff and 0 says it holds no sound at all, which is
/// an error.
const SILENT: [u8; 3] = [0xf8, 0xff, 0xfe];

/// When the beep starts, in milliseconds.
fn starts(sound: &Samples) -> f64 {
    sound.iter().position(|s| s[0].abs() > 0.1).unwrap() as f64 / 48.0
}

#[test]
fn a_sound_is_on_time_in_every_format() {
    // Encoders add up to a tenth of a second in front, which must not be heard.
    for (name, off) in [
        ("beep.wav", 0.1),
        ("beep-44.wav", 0.1),
        ("beep.flac", 0.1),
        ("beep.mp3", 1.0),
        ("beep.m4a", 1.0),
        ("beep.ogg", 1.0),
        ("beep.opus", 1.0),
        ("beep.webm", 1.5),
        ("video.mp4", 1.0),
        ("video.mov", 0.1),
        ("pieces.mp4", 1.0),
        ("stream.ogg", 3.0),
    ] {
        let sound = beep(name);
        let at = starts(&sound);
        assert!((at - 500.0).abs() <= off + 0.3, "{name}: {at}");
        let long = sound.len() as f64 / 48.0;
        assert!((990.0..1100.0).contains(&long), "{name}: {long}");
        let top = sound.iter().flatten().fold(0.0f32, |top, x| top.max(x.abs()));
        assert!((0.4..0.62).contains(&top), "{name}: {top}");
    }
}

#[test]
fn sound_that_starts_after_its_picture_stays_there() {
    // The sound is 0.3 seconds later than the picture.
    for name in ["late.mp4", "late.webm"] {
        let at = starts(&beep(name));
        assert!((at - 800.0).abs() < 2.0, "{name}: {at}");
    }
}

#[test]
fn what_was_trimmed_off_a_video_is_not_heard() {
    // Its edit list plays from 0.4 to 0.7 seconds of the recorded sound.
    let sound = beep("trimmed.mp4");
    assert!((starts(&sound) - 100.0).abs() < 1.5, "{}", starts(&sound));
    assert!((sound.len() as f64 / 48.0 - 300.0).abs() < 1.5, "{}", sound.len());
}

#[test]
fn a_surround_recording_keeps_every_voice() {
    // The beep is in the middle channel only.
    let sound = beep("surround.flac");
    let top = |side: usize| sound.iter().fold(0.0f32, |top, s| top.max(s[side].abs()));
    assert!((top(0) - 0.5 * 0.707).abs() < 0.02 && top(0) == top(1), "{}", top(0));
}

#[test]
fn only_sound_in_the_folder_is_read() {
    let folder = Folder::new(FIXTURES);
    assert!(folder.read("beep.wav").is_ok());
    let no = |src: &str| folder.read(src).unwrap_err();
    assert_eq!(no("no.wav"), "There is no file `no.wav` in the clip's folder.");
    for out in ["../mix.rs", "/etc/hostname", "", "./../mix.rs"] {
        assert!(no(out).ends_with("is not a path in the clip's folder."), "{out}");
    }
    assert_eq!(no("make.sh"), "`make.sh` is not a sound or video file that can be read.");
    assert_eq!(no("silent.mp4"), "`silent.mp4` has no sound.");

    let temp = std::env::temp_dir().join(format!("canvas-sound-{}", std::process::id()));
    std::fs::create_dir_all(&temp).unwrap();
    std::os::unix::fs::symlink(Path::new(FIXTURES).join("beep.wav"), temp.join("link.wav"))
        .unwrap();
    let led_out = Folder::new(&temp).read("link.wav").unwrap_err();
    // Half a file plays as far as it goes, and never panics.
    for name in ["beep.wav", "beep.mp3", "beep.webm", "video.mp4", "beep.opus", "beep.flac"] {
        let whole = std::fs::read(Path::new(FIXTURES).join(name)).unwrap();
        for part in [3, 40, whole.len() / 2, whole.len() - 7] {
            std::fs::write(temp.join(name), &whole[..part]).unwrap();
            let _ = Folder::new(&temp).read(name);
        }
    }
    // Cut off after what says how it plays: it is still in time.
    let whole = std::fs::read(Path::new(FIXTURES).join("pieces.mp4")).unwrap();
    std::fs::write(temp.join("pieces.mp4"), &whole[..whole.len() - 300]).unwrap();
    let at = starts(&Folder::new(&temp).read("pieces.mp4").unwrap());
    assert!((at - 500.0).abs() < 1.5, "{at}");
    // A rate that no recording has.
    let mut wrong = std::fs::read(Path::new(FIXTURES).join("beep.wav")).unwrap();
    wrong[24..28].fill(0xff);
    std::fs::write(temp.join("wrong.wav"), wrong).unwrap();
    assert!(Folder::new(&temp).read("wrong.wav").is_err());
    // Two recordings in one file are not cut to one without a word.
    let one = std::fs::read(Path::new(FIXTURES).join("beep.opus")).unwrap();
    let two = std::fs::read(Path::new(FIXTURES).join("beep.ogg")).unwrap();
    std::fs::write(temp.join("both.ogg"), [one, two].concat()).unwrap();
    let both = Folder::new(&temp).read("both.ogg").unwrap_err();
    // A damaged packet of 20 milliseconds does not move what comes after it.
    let mut hurt = std::fs::read(Path::new(FIXTURES).join("beep.webm")).unwrap();
    let silent: Vec<_> = (0..hurt.len() - 3).filter(|&n| hurt[n..n + 3] == SILENT).collect();
    hurt[silent[9]..][..3].copy_from_slice(&[0xff, 0, 0]);
    std::fs::write(temp.join("hurt.webm"), hurt).unwrap();
    let at = starts(&Folder::new(&temp).read("hurt.webm").unwrap());
    assert!((at - 500.0).abs() < 1.8, "{at}");
    std::fs::remove_dir_all(&temp).unwrap();
    assert!(both.ends_with("is several recordings in one file. Save them as one."), "{both}");
    assert_eq!(led_out, "`link.wav` leads out of the clip's folder.");
}
