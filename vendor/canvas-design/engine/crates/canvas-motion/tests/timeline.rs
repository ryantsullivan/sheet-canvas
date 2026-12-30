use canvas_motion::{Ease, Names, ParseError, Timeline, Value};

const SCENE: &str = include_str!("../../../../src/motion/fixtures/scene.timeline.json");

fn messages(text: &str, length: Option<f64>) -> Vec<String> {
    let timeline = Timeline::parse(text).expect("can be read");
    let problems = timeline.problems(&Names::default(), length);
    problems.into_iter().map(|p| format!("{}: {}", p.field, p.message)).collect()
}

/// A timeline with one track, `it`, that has these fields.
fn track(fields: &str) -> String {
    format!(r#"{{ "version": 1, "tracks": {{ "it": {{ {fields} }} }} }}"#)
}

#[test]
fn reads_and_writes_the_example_as_it_is() {
    let timeline = Timeline::parse(SCENE).unwrap();
    assert_eq!(timeline.to_json(), SCENE);
    assert_eq!(timeline.problems(&Names::default(), Some(8.0)), []);

    let bar = &timeline.tracks["bar-access"];
    assert_eq!(bar.enter.as_ref().unwrap().ease, Some(Ease::Curve([0.2, 0.0, 0.0, 1.0])));
    assert_eq!(bar.properties["x"][1].value, Value::Number(120.0));
    assert_eq!(bar.properties["x"][1].ease, Some(Ease::Named("out".into())));
}

#[test]
fn moving_one_bar_changes_one_line() {
    let mut timeline = Timeline::parse(SCENE).unwrap();
    timeline.tracks["title"].enter.as_mut().unwrap().at = 0.1 + 0.2;
    let after = timeline.to_json();
    let changed: Vec<_> = SCENE.lines().zip(after.lines()).filter(|(a, b)| a != b).collect();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].1.trim(), r#""enter": { "at": 0.3, "dur": 0.6, "preset": "rise" },"#);
}

#[test]
fn keeps_what_it_does_not_know() {
    let text = r#"{
  "version": 1,
  "tracks": {
    "it": {
      "enter": { "at": 1, "dur": 1, "sound": "tick" },
      "x": [[0, 1]],
      "media": { "to": 5, "from": 2 },
      "cuts": [],
      "ranges": [[0.12345, 1.123456]],
      "locked": true
    }
  },
  "camera": {
    "scale": 2,
    "--mood": "calm"
  },
  "markers": [{ "at": 2, "name": "here" }]
}
"#;
    assert_eq!(Timeline::parse(text).unwrap().to_json(), text);
}

#[test]
fn an_empty_timeline_is_short() {
    assert_eq!(Timeline::default().to_json(), "{\n  \"version\": 1,\n  \"tracks\": {}\n}\n");
    assert_eq!(Timeline::parse(r#"{"version":1}"#).unwrap(), Timeline::default());
}

#[test]
fn does_not_open_what_it_would_damage() {
    let newer = Timeline::parse(r#"{ "version": 2, "tracks": [] }"#);
    assert_eq!(newer, Err(ParseError::Newer(2)));
    let why = |text: &str| Timeline::parse(text).unwrap_err().to_string();
    assert!(why("{}").contains("\"version\" has to be 1"));
    assert!(why("{").contains("cannot be read"));
    for twice in [
        r#"{ "version": 1, "tracks": { "a": {}, "a": { "x": [[0, 1]] } } }"#,
        r#"{ "version": 1, "tracks": { "b": { "a": [[0, 1]], "a": [[0, 2]] } } }"#,
        r#"{ "version": 1, "tracks": { "b": { "enter": { "at": 1, "a": 1, "a": 2 } } } }"#,
    ] {
        assert!(why(twice).contains("\"a\" is there twice"), "{}", why(twice));
    }
}

#[test]
fn says_where_the_shape_is_wrong() {
    let why = |fields: &str| Timeline::parse(&track(fields)).unwrap_err().to_string();
    for (fields, says) in [
        (r#""enter": { "dur": 1 }"#, "in \"it\", \"enter\": missing field `at`"),
        (r#""origin": [0.5, 1, 7]"#, "\"origin\": invalid length 3"),
        (r#""x": 12"#, "\"x\" has to be a list of keyframes"),
        (r#""x": [[0]]"#, "a keyframe is [seconds, value]"),
        (r#""x": [[0, 1, 2]]"#, "a keyframe is [seconds, value]"),
        (r#""film": [{ "src": "a", "at": 0 }]"#, "\"film\": missing field `out`"),
        (r#""--level": "high""#, "\"--level\" has to be a list of keyframes"),
    ] {
        assert!(why(fields).contains(says), "{fields}: {}", why(fields));
    }
}

#[test]
fn says_what_would_not_play() {
    for (fields, says) in [
        (r#""enter": { "at": 1, "dur": 1, "preset": "explode" }"#, "no preset \"explode\""),
        (r#""enter": { "at": 1, "dur": -1 }"#, "\"dur\" has to be"),
        (r#""enter": { "at": 1, "dur": 1, "ease": "bouncy" }"#, "no ease \"bouncy\""),
        (r#""enter": { "at": 1, "dur": 1, "ease": [2, 0, 0, 1] }"#, "from 0 to 1"),
        (r#""enter": { "at": 1, "dur": 1 }, "exit": { "at": 1.5, "dur": 1 }"#, "before it has"),
        (r#""exit": { "at": 9, "dur": 1 }"#, "after the scene ends, at 8 s"),
        (r#""x": [[2, 0], [1, 5]]"#, "has to come after the one at 2 s"),
        (r#""x": [[1, 0], [1, 5]]"#, "has to come after the one at 1 s"),
        (r#""x": []"#, "no keyframes"),
        (r#""x": [[0, "left"]]"#, "have to be numbers"),
        (r#""fill": [[0, 3]]"#, "have to be colours"),
        (r#""fill": [[0, "teal"]]"#, "not a colour"),
        (r#""width": [[0, 3]]"#, "no property \"width\""),
        (r#""exit": { "at": 7.8, "dur": 2 }"#, "cut off: the scene ends at 8 s"),
        (r#""film": [{ "src": "a", "at": 0, "in": 3, "out": 3 }]"#, "come after \"in\""),
        (r#""film": [{ "src": "", "at": 0, "out": 3 }]"#, "name its file"),
        (r#""film": [{ "src": "a", "at": 9, "out": 3 }]"#, "after the scene ends"),
        (
            r#""film": [{ "src": "a", "at": 0, "out": 3 }, { "src": "a", "at": 2, "out": 3 }]"#,
            "before the one at 0 s has ended",
        ),
        (r#""x": [[1.0005, 0], [1.0011, 5]]"#, "has to come after"),
        (r#""opacity": [[0, -3]]"#, "from 0 to 1"),
        (r#""blur": [[0, -3]]"#, "from 0 to 1000"),
        (r#""origin": [1e300, 5]"#, "from -10 to 10"),
        (r#""x": [[0, 1e306]]"#, "from -1000000000 to"),
    ] {
        let found = messages(&track(fields), Some(8.0));
        assert_eq!(found.len(), 1, "{fields}: {found:?}");
        assert!(found[0].contains(says), "{fields}: {found:?}");
    }
    assert!(
        messages(r#"{ "version": 1, "camera": { "scale": [[0, 1]] } }"#, None)[0]
            .contains("The camera has no \"scale\"")
    );
}

#[test]
fn a_camera_has_its_own_properties() {
    for zoom in ["1.4", "[[0]]"] {
        let text = format!(r#"{{ "version": 1, "camera": {{ "zoom": {zoom} }} }}"#);
        let why = Timeline::parse(&text).unwrap_err().to_string();
        assert!(why.contains("in \"camera\", \"zoom\""), "{why}");
    }
}

#[test]
fn numbers_of_the_scenes_own_are_written_in_full() {
    let text = track(
        r#""--rate": [[0, 0.00004], [2, 1]], "--count": [[0, 15094399609865]], "x": [[0, 1.23456]]"#,
    );
    assert_eq!(messages(&text, None), Vec::<String>::new());
    let written = Timeline::parse(&text).unwrap().to_json();
    assert!(written.contains("[[0, 15094399609865]]"), "{written}");
    assert!(written.contains("[[0, 0.00004], [2, 1]]"), "{written}");
    assert!(written.contains("[[0, 1.2346]]"), "{written}");
}

#[test]
fn what_is_written_can_be_read_again() {
    let text = track(r#""x": [[0, 1e306], [1, -0.00001]]"#);
    let written = Timeline::parse(&text).unwrap().to_json();
    assert!(Timeline::parse(&written).is_ok(), "{written}");
}

#[test]
fn a_kit_adds_names() {
    let text = track(r#""enter": { "at": 1, "dur": 1, "preset": "unfold", "ease": "brand" }"#);
    let timeline = Timeline::parse(&text).unwrap();
    assert_eq!(timeline.problems(&Names::default(), None).len(), 2);
    let kit = Names { presets: vec!["unfold".into()], eases: vec!["brand".into()] };
    assert_eq!(timeline.problems(&kit, None), []);
}

#[test]
fn a_trim_changes_one_line() {
    let text = r#"{
  "version": 1,
  "tracks": {
    "desk": {
      "enter": { "at": 0, "dur": 0.5 },
      "film": [
        { "src": "media/desk.mp4", "at": 0.5, "in": 2, "out": 4.5 },
        { "src": "media/desk.mp4", "at": 3, "in": 6, "out": 8, "gain": -3, "muted": true, "later": 1 }
      ],
      "x": [[0, 1]]
    }
  }
}
"#;
    let mut timeline = Timeline::parse(text).unwrap();
    assert_eq!(timeline.to_json(), text);
    assert_eq!(timeline.problems(&Names::default(), Some(8.0)), []);
    let film = timeline.tracks["desk"].film.as_mut().unwrap();
    assert_eq!((film[0].from(), film[0].until()), (2.0, 3.0));
    film[0].end = 4.0;
    assert_eq!(timeline.to_json(), text.replace("\"out\": 4.5", "\"out\": 4"));
}
