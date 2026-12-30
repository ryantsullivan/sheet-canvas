use super::Dice;
use super::voice::{Cut, Filter, Wave, decay, long, smooth};
use crate::Samples;

/// The effects every kit has.
pub const EFFECTS: [&str; 6] = ["tick", "pop", "chime", "thud", "whoosh", "rise"];

/// An effect. `seconds` stretches a `whoosh` or a `rise`; the others last as long as they ring. `None`
/// when there is no such preset.
pub fn effect(preset: &str, seconds: Option<f64>) -> Option<Samples> {
    let lasting = |usual: f64| long(seconds.unwrap_or(usual).clamp(0.05, 60.0));
    let (mut sound, peak): (Samples, f32) = match preset {
        "tick" => (tick(), 0.16),
        "pop" => (pop(), 0.22),
        "chime" => (chime(), 0.22),
        "thud" => (thud(), 0.45),
        "whoosh" => (whoosh(lasting(0.7)), 0.24),
        "rise" => (rise(lasting(2.0)), 0.2),
        _ => return None,
    };
    let top = sound.iter().flatten().fold(0.0f32, |top, x| top.max(x.abs()));
    for sample in &mut sound {
        *sample = sample.map(|x| x * peak / top);
    }
    Some(sound)
}

/// A sound that is the same on both sides and rings out.
fn ringing(seconds: f64, mut voice: impl FnMut() -> f32) -> Samples {
    let len = long(seconds);
    let out = long(0.01);
    (0..len).map(|n| [voice() * ((len - n) as f32 / out as f32).min(1.0); 2]).collect()
}

/// A number lands.
fn tick() -> Samples {
    let (mut wave, mut over) = (Wave::new(0.0), Wave::new(0.0));
    let (mut level, fall) = (1.0f32, decay(0.007));
    ringing(0.06, || {
        let x = (wave.sine(1900.0) + 0.4 * over.sine(4300.0)) * level;
        level *= fall;
        x
    })
}

/// Something small appears.
fn pop() -> Samples {
    let mut wave = Wave::new(0.0);
    let (mut level, mut below) = (1.0f32, 1.0f32);
    let (fall, climb) = (decay(0.035), decay(0.012));
    ringing(0.22, || {
        let x = wave.sine(720.0 - 420.0 * f64::from(below)) * level;
        level *= fall;
        below *= climb;
        x
    })
}

/// It is done, or it is good news.
fn chime() -> Samples {
    // The parts of a struck bar, two notes a fourth apart.
    let mut parts =
        [(880.0, 1.0, 0.0), (880.0 * 2.76, 0.3, 0.0), (1174.66, 0.9, 0.09), (3242.1, 0.22, 0.09)]
            .map(|(hertz, level, after): (f64, f32, f64)| {
                let fall = decay(420.0 / hertz);
                (Wave::new(0.0), hertz, level, fall, long(after))
            });
    let mut n = 0;
    ringing(2.2, || {
        let mut sum = 0.0;
        for (wave, hertz, level, fall, after) in &mut parts {
            if n >= *after {
                sum += wave.sine(*hertz) * *level * ((n - *after) as f32 / 60.0).min(1.0);
                *level *= *fall;
            }
        }
        n += 1;
        sum
    })
}

/// Something heavy lands.
fn thud() -> Samples {
    let mut wave = Wave::new(0.0);
    let (mut level, mut bend) = (1.0f32, 1.0f32);
    let (fall, settle) = (decay(0.14), decay(0.03));
    let mut dice = Dice(7);
    let mut filter = Filter::default();
    let cut = Cut::new(300.0, 1.4);
    ringing(0.8, || {
        let knock = filter.run(dice.noise(), cut).low * bend;
        let x = (wave.sine(48.0 + 80.0 * f64::from(bend)) + knock) * level;
        level *= fall;
        bend *= settle;
        x
    })
}

/// Something goes past, from left to right. It is loudest just after the middle.
fn whoosh(len: usize) -> Samples {
    let mut dice = Dice(11);
    let (mut one, mut two) = (Filter::default(), Filter::default());
    let mut cut = Cut::new(400.0, 0.9);
    (0..len)
        .map(|n| {
            let at = n as f32 / len as f32;
            let near = if at < 0.55 { smooth(at / 0.55) } else { smooth((1.0 - at) / 0.45) };
            if n % 32 == 0 {
                cut = Cut::new(350.0 + 2600.0 * f64::from(near * near), 0.9);
            }
            let x = two.run(one.run(dice.noise(), cut).band, cut).band * near * near;
            [x * (1.0 - 0.6 * at), x * (0.4 + 0.6 * at)]
        })
        .collect()
}

/// It builds up to a moment, which is its end.
fn rise(len: usize) -> Samples {
    let mut dice = Dice(13);
    let mut air = [Filter::default(), Filter::default()];
    let mut waves = [0.0, 0.3, 0.6].map(Wave::new);
    let mut cut = Cut::new(300.0, 1.0);
    let out = long(0.08).min(len / 4).max(1);
    (0..len)
        .map(|n| {
            let at = n as f32 / len as f32;
            if n % 32 == 0 {
                cut = Cut::new(300.0 + 3200.0 * f64::from(at * at), 1.0);
            }
            // Up a fifth, slowly at first.
            let hertz = 220.0 * (1.0 + 0.5 * f64::from(at * at));
            let [a, b, c] = waves.each_mut();
            let tone = a.sine(hertz) + 0.5 * b.sine(hertz * 2.003) + 0.25 * c.sine(hertz * 3.0);
            let level = at * at * ((len - n) as f32 / out as f32).min(1.0);
            air.each_mut().map(|air| (0.35 * tone + 0.8 * air.run(dice.noise(), cut).band) * level)
        })
        .collect()
}
