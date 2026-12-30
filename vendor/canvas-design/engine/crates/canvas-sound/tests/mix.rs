use std::collections::HashMap;

use canvas_sound::{
    EFFECTS, Event, MUSIC, Mix, RATE, Samples, Scene, Timing, Track, effect, loudness, mix, music,
    sample_at, true_peak,
};
use serde_json::{Value, json};

/// A voice of a kind: a second of buzz, half a second of nothing.
fn voice(seconds: f64) -> Samples {
    (0..(seconds * f64::from(RATE)) as usize)
        .map(|n| {
            if n % 72_000 < 48_000 { [((n % 320) as f32 / 160.0 - 1.0) * 0.1; 2] } else { [0.0; 2] }
        })
        .collect()
}

/// Two scenes of 5 seconds, and one that is hidden. The bar lands 1.5 seconds into the second.
fn play(cues: Value, fps: u32) -> Mix {
    let scene = |id: &str, start| Scene { id: id.into(), start, frames: 5 * u64::from(fps) };
    let timing = Timing {
        fps,
        scenes: vec![scene("one", 0), scene("two", 5 * u64::from(fps))],
        hidden: vec!["three".into()],
        moment: &|scene, element, event| match (scene, element, event) {
            ("two", "bar", Event::Enter) => Some(1.0),
            ("two", "bar", Event::Landed) => Some(1.5),
            _ => None,
        },
    };
    let files = HashMap::from([("media/take.wav", voice(8.0)), ("media/film.mp4", voice(20.0))]);
    mix(cues.as_array().unwrap(), &timing, &mut |src| {
        files.get(src).cloned().ok_or_else(|| format!("There is no file `{src}`."))
    })
}

fn track(cues: Value) -> Track {
    let mix = play(cues, 30);
    assert_eq!(mix.problems, []);
    mix.track.unwrap()
}

fn problem(cue: Value) -> String {
    let mix = play(json!([cue]), 30);
    assert_eq!(mix.track, None);
    assert_eq!(mix.problems.len(), 1, "{:?}", mix.problems);
    mix.problems[0].message.clone()
}

/// The first sample that is not silent.
fn first(track: &Track) -> usize {
    track.samples.iter().position(|s| s[0] != 0.0 || s[1] != 0.0).unwrap()
}

fn level(samples: &[[f32; 2]]) -> f64 {
    let power: f64 = samples.iter().flatten().map(|x| f64::from(x * x)).sum();
    10.0 * (power / samples.len() as f64 / 2.0).log10()
}

fn whole_mix() -> Value {
    json!([
        { "id": "bed", "kind": "music", "preset": "drive" },
        { "id": "take", "kind": "narration", "src": "media/take.wav", "at": 1 },
        { "id": "film", "kind": "media", "src": "media/film.mp4", "scene": "two", "in": 3, "out": 5 },
        { "id": "tick", "kind": "effect", "preset": "tick", "scene": "two", "element": "bar" },
    ])
}

#[test]
fn a_mix_is_the_same_each_time_and_on_each_machine() {
    let wav = track(whole_mix()).to_wav();
    assert_eq!(wav, track(whole_mix()).to_wav());
    // Written down, so a machine that works anything out differently is found.
    let sum = wav.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
    });
    assert_eq!(format!("{sum:016x}"), "84c2934737b1a572");
}

#[test]
fn a_mix_is_as_long_as_its_frames() {
    for fps in [24, 30, 60, 7] {
        let mix = play(json!([{ "id": "bed", "kind": "music" }]), fps);
        let track = mix.track.unwrap();
        assert_eq!(track.samples.len() as u64, sample_at(10 * u64::from(fps), fps));
        assert_eq!(track.samples.len(), 480_000);
        // Frame by frame, with nothing lost or doubled between them.
        let frames: Vec<_> = (0..10 * u64::from(fps)).map(|n| track.part(n, 1)).collect();
        let joined: Samples = frames.into_iter().flat_map(|part| part.samples).collect();
        assert_eq!(joined, track.samples);
    }
    // 7 frames a second do not divide the samples, and an hour in it is still on time.
    assert_eq!(sample_at(7 * 3600, 7), 3600 * 48_000);
    assert_eq!(sample_at(1, 7), 6857);
}

#[test]
fn a_sound_starts_on_its_sample() {
    let pop = effect("pop", None).unwrap();
    let begins = pop.iter().position(|s| s[0] != 0.0).unwrap();
    let at = |cue: Value| first(&track(json!([cue]))) - begins;
    let cue = |more: Value| {
        let mut cue = json!({ "id": "a", "kind": "effect", "preset": "pop" });
        cue.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        cue
    };
    assert_eq!(at(cue(json!({}))), 0);
    assert_eq!(at(cue(json!({ "at": 0.123 }))), 5904);
    assert_eq!(at(cue(json!({ "scene": "two", "at": 1 }))), 6 * 48_000);
    assert_eq!(at(cue(json!({ "scene": "two", "element": "bar" }))), 6 * 48_000 + 24_000);
    let entering = json!({ "scene": "two", "element": "bar", "event": "enter", "at": -0.25 });
    assert_eq!(at(cue(entering)), 6 * 48_000 - 12_000);
    // The same moment at any frame rate.
    let cues = json!([cue(json!({ "scene": "two", "at": 1 }))]);
    assert_eq!(
        play(cues.clone(), 24).track.unwrap().samples,
        play(cues, 60).track.unwrap().samples
    );
}

#[test]
fn music_makes_way_for_a_voice() {
    let bed = json!({ "id": "bed", "kind": "music", "preset": "calm" });
    let take =
        json!({ "id": "take", "kind": "narration", "src": "media/take.wav", "at": 4, "out": 1 });
    let mut loud = bed.clone();
    loud["duck"] = json!(0);
    let (ducked, not) = (track(json!([bed, take])), track(json!([loud, take])));
    // Without the voice's own level in the way: how much of the music is left beside it.
    let ratio = |seconds: f64| {
        let at = (seconds * 48_000.0) as usize;
        level(&ducked.samples[at..at + 4800]) - level(&not.samples[at..at + 4800])
    };
    let before = ratio(1.0);
    assert!((ratio(5.2) - before + 12.0).abs() < 0.5, "{} {before}", ratio(5.2));
    assert!((ratio(8.0) - before).abs() < 0.5);
    // Nobody hears this one, so there is nothing to make way for.
    let faint =
        json!({ "id": "film", "kind": "media", "src": "media/film.mp4", "out": 10, "gain": -50 });
    let mixed = [track(json!([bed, faint])), track(json!([loud, faint]))];
    assert_eq!(mixed[0], mixed[1]);
}

/// A clip with one recording, at a level of our choice.
fn with(level: f32, seconds: f64, kind: &str) -> f64 {
    let timing = Timing {
        fps: 30,
        scenes: vec![Scene { id: "one".into(), start: 0, frames: 300 }],
        hidden: vec![],
        moment: &|_, _, _| None,
    };
    let cue = json!({ "id": "a", "kind": kind, "src": "a" });
    let sound: Samples = voice(seconds).iter().map(|s| s.map(|x| x * level)).collect();
    let before = self::level(&sound);
    let mixed = mix(&[cue], &timing, &mut |_| Ok(sound.clone())).track.unwrap();
    self::level(&mixed.samples[..sound.len()]) - before
}

#[test]
fn quiet_recordings_are_turned_up_as_far_as_makes_sense() {
    // A word of 0.3 seconds, as much as a whole take.
    let (word, take) = (with(0.1, 0.3, "narration"), with(0.1, 1.0, "narration"));
    assert!(word > 10.0 && (word - take).abs() < 2.0, "{word} {take}");
    // The room of a quiet video.
    let room = with(0.03, 8.0, "media");
    assert!((5.0..6.1).contains(&room), "{room}");
}

#[test]
fn a_mix_has_the_usual_loudness_and_never_clips() {
    let mixed = track(whole_mix());
    let loud = loudness(&mixed.samples).unwrap();
    assert!((loud + 16.0).abs() < 0.5, "{loud}");
    let bed = |gain| track(json!([{ "id": "bed", "kind": "music", "gain": gain }]));
    assert!((loudness(&bed(0).samples).unwrap() + 16.0).abs() < 0.5);
    // Turned down on purpose stays down.
    assert!((loudness(&bed(-20).samples).unwrap() + 36.0).abs() < 0.5);

    let hits: Vec<_> = (0..12)
        .map(|n| json!({ "id": format!("t{n}"), "kind": "effect", "preset": "thud", "gain": 12 }))
        .collect();
    assert!(true_peak(&track(json!(hits)).samples) < 0.86);
    // Effects stay as loud as they are when the music beside them is turned down.
    let hit = json!({ "id": "t", "kind": "effect", "preset": "thud", "at": 4 });
    let alone = true_peak(&track(json!([hit])).samples);
    let quiet = json!({ "id": "bed", "kind": "music", "gain": -60 });
    let beside = true_peak(&track(json!([hit, quiet])).samples);
    assert!((alone - beside).abs() < 0.01, "{alone} {beside}");
    // One that is cut short fades instead of clicking.
    let cut = json!([{ "id": "t", "kind": "effect", "preset": "chime", "seconds": 0.5 }]);
    assert!(track(cut).samples[23_999][0].abs() < 0.001);
    // A tick by itself is not blown up to the loudness of a voice.
    let tick = track(json!([{ "id": "t", "kind": "effect", "preset": "tick" }]));
    assert!(true_peak(&tick.samples) < 0.2);
}

#[test]
fn every_preset_sounds_and_ends() {
    for preset in MUSIC {
        let long = music(preset, 20 * 48_000, None, None, 0).unwrap();
        let short = music(preset, 16 * 48_000, None, None, 0).unwrap();
        assert_eq!(long[..8 * 48_000], short[..8 * 48_000], "{preset} changes when it grows");
        assert_ne!(long, music(preset, 20 * 48_000, None, None, 1).unwrap());
        assert!(loudness(&long).unwrap() > -40.0);
        for len in [0, 1, 4800, 70_000] {
            assert_eq!(music(preset, len, None, None, 0).unwrap().len(), len);
        }
    }
    for preset in EFFECTS {
        let sound = effect(preset, None).unwrap();
        assert!(level(&sound) > -50.0, "{preset}");
        let end = sound.last().unwrap()[0].abs();
        assert!(end < 0.002, "{preset} stops at {end}");
        assert!(sound.iter().flatten().all(|x| x.is_finite()));
    }
    assert_eq!(effect("rise", Some(3.0)).unwrap().len(), 144_000);
}

#[test]
fn what_cannot_be_played_is_said_and_the_rest_plays() {
    let effect = |more: (&str, Value)| {
        let mut cue = json!({ "id": "a", "kind": "effect", "preset": "tick" });
        cue[more.0] = more.1;
        problem(cue)
    };
    assert!(effect(("kind", json!("smell"))).starts_with("`smell` is not a kind"));
    assert!(effect(("preset", json!("boom"))).contains("no effect `boom`; there is tick, pop"));
    assert!(effect(("gain", json!(40))).starts_with("`gain` is 40; it must be from -60 to 12"));
    assert!(effect(("at", json!("soon"))).starts_with("It cannot be read"));
    assert!(effect(("at", json!(10))).starts_with("It starts after"));
    assert!(effect(("at", json!(-3))).starts_with("It is over before"));
    assert!(effect(("scene", json!("four"))).starts_with("There is no scene `four`"));
    assert!(effect(("element", json!("bar"))).starts_with("It names an element but"));
    let gone = json!({ "id": "a", "kind": "effect", "preset": "tick", "scene": "two", "element": "bar", "event": "gone" });
    assert_eq!(problem(gone), "Scene `two` has no element `bar` with an exit.");
    let take = |more: Value| {
        let mut cue = json!({ "id": "a", "kind": "narration" });
        cue.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        problem(cue)
    };
    assert!(take(json!({})).starts_with("It has no `src`"));
    assert!(take(json!({ "src": "no.wav" })).starts_with("There is no file"));
    assert!(take(json!({ "src": "media/take.wav", "in": 9 })).contains("at 8.0 seconds"));
    assert!(
        take(json!({ "src": "media/take.wav", "in": 2, "out": 1 })).contains("later than its `in`")
    );

    let mix = play(
        json!([
            { "id": "bad", "kind": "effect" },
            { "id": "good", "kind": "effect", "preset": "pop" },
            { "id": "late", "kind": "narration", "src": "media/take.wav", "at": 5 },
            { "id": "off", "kind": "effect", "preset": "pop", "muted": true },
            { "id": "hidden", "kind": "effect", "preset": "pop", "scene": "three" },
        ]),
        30,
    );
    assert!(mix.track.is_some());
    let said: Vec<_> = mix.problems.iter().map(|p| (&*p.cue, &*p.message)).collect();
    assert_eq!(said[0].0, "bad");
    assert_eq!(said[1], ("late", "The clip ends 3.0 seconds before it does."));
    assert_eq!(said.len(), 2);
}

#[test]
fn nothing_to_hear_is_no_track() {
    assert_eq!(play(json!([]), 30).track, None);
    assert_eq!(play(json!([{ "id": "a", "kind": "music", "muted": true }]), 30).track, None);
}
