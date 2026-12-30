//! The parts instruments are made of.

use std::f64::consts::PI;
use std::sync::OnceLock;

use crate::RATE;

const RATE_F: f64 = RATE as f64;

/// Samples in this many seconds.
pub fn long(seconds: f64) -> usize {
    (seconds * RATE_F).round().max(0.0) as usize
}

/// How often a note swings a second. 69 is the A of a tuning fork, and 1 is a half step.
pub fn hertz(note: f64) -> f64 {
    440.0 * libm::pow(2.0, (note - 69.0) / 12.0)
}

/// What a level is multiplied by each sample to fall to about a third in `seconds`.
pub fn decay(seconds: f64) -> f32 {
    libm::exp(-1.0 / (seconds * RATE_F)) as f32
}

/// A sine, from a table: `at` counts whole swings.
fn sine(at: f64) -> f32 {
    const SIZE: usize = 4096;
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        (0..=SIZE).map(|n| libm::sin(2.0 * PI * n as f64 / SIZE as f64) as f32).collect()
    });
    let place = (at - at.floor()) * SIZE as f64;
    let n = (place as usize).min(SIZE - 1);
    table[n] + (table[n + 1] - table[n]) * (place - n as f64) as f32
}

/// Something that swings.
pub struct Wave {
    at: f64,
}

impl Wave {
    /// Start `at` a part of a swing.
    pub fn new(at: f64) -> Self {
        Self { at }
    }

    fn step(&mut self, hertz: f64) -> (f64, f64) {
        let step = hertz / RATE_F;
        let at = self.at;
        self.at += step;
        self.at -= self.at.floor();
        (at, step)
    }

    pub fn sine(&mut self, hertz: f64) -> f32 {
        sine(self.step(hertz).0)
    }

    /// A sine pushed back and forth by `by` swings.
    pub fn bent(&mut self, hertz: f64, by: f32) -> f32 {
        sine(self.step(hertz).0 + f64::from(by))
    }

    /// A sawtooth with its corner rounded, so that it does not ring.
    pub fn saw(&mut self, hertz: f64) -> f32 {
        let (at, step) = self.step(hertz);
        let corner = if at < step {
            let x = at / step;
            2.0 * x - x * x - 1.0
        } else if at > 1.0 - step {
            let x = (at - 1.0) / step;
            x * x + 2.0 * x + 1.0
        } else {
            0.0
        };
        (2.0 * at - 1.0 - corner) as f32
    }
}

/// A filter that can move while it runs.
#[derive(Default)]
pub struct Filter {
    one: f32,
    two: f32,
}

/// What a [`Filter`] lets through.
pub struct Bands {
    pub low: f32,
    pub band: f32,
    pub high: f32,
}

/// Where a filter cuts, worked out once.
#[derive(Clone, Copy)]
pub struct Cut {
    g: f32,
    k: f32,
}

impl Cut {
    /// `width` is 1.4 for a plain filter, and less for one that rings.
    pub fn new(hertz: f64, width: f32) -> Self {
        let hertz = hertz.clamp(10.0, RATE_F * 0.45);
        Self { g: libm::tan(PI * hertz / RATE_F) as f32, k: width }
    }
}

impl Filter {
    pub fn run(&mut self, x: f32, cut: Cut) -> Bands {
        let Cut { g, k } = cut;
        let a = 1.0 / (1.0 + g * (g + k));
        let v = x - self.two;
        let band = a * (self.one + g * v);
        let low = self.two + g * band;
        self.one = 2.0 * band - self.one;
        self.two = 2.0 * low - self.two;
        Bands { low, band, high: x - k * band - low }
    }
}

/// A smooth step from 0 to 1 as `x` goes from 0 to 1.
pub fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}
