use super::Dice;
use super::voice::{Cut, Filter, Wave, decay, hertz, long, smooth};
use crate::Samples;

/// The sound of a piece while it is made: what is heard as it is, and what goes to the room.
pub struct Stage {
    pub dry: Samples,
    pub room: Vec<f32>,
}

/// One note, or one hit of a drum.
#[derive(Clone, Copy)]
pub struct Note {
    /// The sample it starts at.
    pub at: usize,
    pub note: f64,
    /// How long it is held, in samples.
    pub hold: usize,
    pub level: f32,
    /// From -1, left, to 1, right.
    pub side: f32,
}

impl Stage {
    pub fn new(len: usize) -> Self {
        Self { dry: vec![[0.0; 2]; len], room: vec![0.0; len] }
    }

    /// Play a note of `len` samples. `room` is how much of it goes to the room.
    fn play(
        &mut self,
        note: Note,
        len: usize,
        room: f32,
        mut voice: impl FnMut(usize) -> [f32; 2],
    ) {
        let sides =
            [(1.0 - note.side).min(1.0), (1.0 + note.side).min(1.0)].map(|s| s * note.level);
        let end = note.at.saturating_add(len).min(self.dry.len());
        for at in note.at..end {
            let [left, right] = voice(at - note.at);
            self.dry[at][0] += left * sides[0];
            self.dry[at][1] += right * sides[1];
            self.room[at] += (left + right) * 0.5 * note.level * room;
        }
    }

    /// A soft held sound of many strings.
    pub fn pad(&mut self, note: Note, bright: f64) {
        let (rise, fall) = (long(0.7), long(1.4));
        let base = hertz(note.note);
        // Slightly out of tune with each other, which is what makes them many.
        let mut strings = [-0.11, -0.04, 0.05, 0.12]
            .map(|off| (Wave::new(off * 7.3 + 1.0), base * hertz(69.0 + off) / 440.0));
        let mut filters = [Filter::default(), Filter::default()];
        let cut = Cut::new(bright, 1.4);
        self.play(note, note.hold + fall, 0.5, |n| {
            let held = 1.0 - smooth((n as f32 - note.hold as f32) / fall as f32);
            let level = smooth(n as f32 / rise as f32) * held * 0.25;
            let [a, b, c, d] = strings.each_mut().map(|(wave, hertz)| wave.saw(*hertz));
            let mut side = 0;
            [a + 0.4 * b + c, 0.4 * a + b + d].map(|x| {
                side += 1;
                filters[side - 1].run(x, cut).low * level
            })
        });
    }

    /// A string that is picked: bright at first, then round.
    pub fn pluck(&mut self, note: Note) {
        let base = hertz(note.note);
        let mut parts = [1.0, 2.0, 3.0, 4.0, 5.0].map(|n| {
            let level = 1.0 / libm::pow(n, 1.4) as f32;
            (Wave::new(0.0), base * n, level, decay(0.55 / n))
        });
        self.play(note, long(2.2), 0.35, |n| {
            let attack = (n as f32 / 96.0).min(1.0);
            let mut sum = 0.0;
            for (wave, hertz, level, fall) in &mut parts {
                sum += wave.sine(*hertz) * *level;
                *level *= *fall;
            }
            [sum * attack * 0.5; 2]
        });
    }

    /// A small bell.
    pub fn bell(&mut self, note: Note) {
        let base = hertz(note.note);
        let (mut tone, mut strike) = (Wave::new(0.0), Wave::new(0.0));
        let (mut level, mut bend) = (0.5f32, 0.35f32);
        let (fall, settle) = (decay(0.9), decay(0.25));
        self.play(note, long(3.6), 0.6, |n| {
            let by = strike.sine(base * 3.5) * bend;
            let x = tone.bent(base, by) * level * (n as f32 / 48.0).min(1.0);
            level *= fall;
            bend *= settle;
            [x; 2]
        });
    }

    pub fn bass(&mut self, note: Note) {
        let base = hertz(note.note);
        let (mut low, mut over) = (Wave::new(0.0), Wave::new(0.0));
        let (rise, fall) = (long(0.012), long(0.12));
        self.play(note, note.hold + fall, 0.0, |n| {
            let held = 1.0 - smooth((n as f32 - note.hold as f32) / fall as f32);
            // The octave above is what small speakers can play of it.
            let x = low.sine(base) + 0.35 * over.sine(base * 2.0);
            [x * smooth(n as f32 / rise as f32) * held * 0.5; 2]
        });
    }

    /// A soft bass drum.
    pub fn kick(&mut self, note: Note) {
        let mut wave = Wave::new(0.0);
        let (mut level, mut bend) = (0.9f32, 1.0f32);
        let (fall, settle) = (decay(0.11), decay(0.022));
        self.play(note, long(0.6), 0.04, |n| {
            let x = wave.sine(46.0 + 90.0 * f64::from(bend)) * level;
            level *= fall;
            bend *= settle;
            [x * (n as f32 / 60.0).min(1.0); 2]
        });
    }

    /// A brushed cymbal.
    pub fn hat(&mut self, note: Note) {
        let mut dice = Dice(note.at as u64);
        let mut filter = Filter::default();
        let cut = Cut::new(7000.0, 1.0);
        let mut level = 0.4f32;
        let fall = decay(0.028);
        self.play(note, long(0.2), 0.1, |n| {
            let x = filter.run(dice.noise(), cut).high * level;
            level *= fall;
            [x * (n as f32 / 48.0).min(1.0); 2]
        });
    }

    /// Everything, in a room with soft walls.
    pub fn finish(mut self, room: f32) -> Samples {
        // Sound comes back from walls at distances that do not divide each other, or it would ring.
        const WALLS: [usize; 6] = [1687, 1931, 2053, 2251, 2399, 2617];
        const CORNERS: [usize; 2] = [613, 239];
        for side in 0..2 {
            // The two ears are a little apart.
            let apart = side * 37;
            let mut walls = WALLS.map(|len| (vec![0.0f32; len + apart], 0, 0.0f32));
            let mut corners = CORNERS.map(|len| (vec![0.0f32; len + apart], 0));
            for (x, out) in self.room.iter().zip(&mut self.dry) {
                let mut sum = 0.0;
                for (line, at, dull) in &mut walls {
                    let back = line[*at];
                    *dull = back * 0.7 + *dull * 0.3;
                    line[*at] = x + *dull * 0.83;
                    *at = (*at + 1) % line.len();
                    sum += back;
                }
                for (line, at) in &mut corners {
                    let back = line[*at];
                    let into = sum + back * 0.5;
                    line[*at] = into;
                    *at = (*at + 1) % line.len();
                    sum = back - into * 0.5;
                }
                out[side] += sum * room / WALLS.len() as f32;
            }
        }
        self.dry
    }
}
