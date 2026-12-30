//! How loud a sound is, and keeping it under what a file can hold.

use std::collections::VecDeque;
use std::f64::consts::PI;

use crate::{RATE, factor};

/// A second-order filter, one state for each channel.
struct Filter {
    b: [f64; 3],
    a: [f64; 2],
    state: [[f64; 2]; 2],
}

impl Filter {
    fn new(b: [f64; 3], a: [f64; 2]) -> Self {
        Self { b, a, state: [[0.0; 2]; 2] }
    }

    fn run(&mut self, channel: usize, x: f64) -> f64 {
        let [s1, s2] = &mut self.state[channel];
        let y = self.b[0] * x + *s1;
        *s1 = self.b[1] * x - self.a[0] * y + *s2;
        *s2 = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// How loud it is to a listener, in LUFS, as ITU-R BS.1770 measures it. `None` when it is silent or
/// shorter than the 0.4 seconds the measure needs.
pub fn loudness(samples: &[[f32; 2]]) -> Option<f64> {
    const STEP: usize = RATE as usize / 10;
    // The two filters of the standard, at 48,000 samples a second.
    let mut shelf = Filter::new(
        [1.535_124_859_586_97, -2.691_696_189_406_38, 1.198_392_810_852_85],
        [-1.690_659_293_182_41, 0.732_480_774_215_85],
    );
    let mut high = Filter::new([1.0, -2.0, 1.0], [-1.990_047_454_833_98, 0.990_072_250_366_21]);
    let steps: Vec<f64> = samples
        .as_chunks::<STEP>()
        .0
        .iter()
        .map(|step| {
            let mut sum = 0.0;
            for sample in step {
                for (channel, &x) in sample.iter().enumerate() {
                    let y = high.run(channel, shelf.run(channel, f64::from(x)));
                    sum += y * y;
                }
            }
            sum / STEP as f64
        })
        .collect();
    let blocks: Vec<f64> = steps.windows(4).map(|four| four.iter().sum::<f64>() / 4.0).collect();
    let lufs = |power: f64| -0.691 + 10.0 * libm::log10(power);
    // The mean of the blocks above a level. Pauses do not count.
    let mean = |least: f64| {
        let heard = blocks.iter().filter(|&&block| lufs(block) > least);
        let (sum, count) = heard.fold((0.0, 0), |(sum, count), block| (sum + block, count + 1));
        (count > 0).then(|| lufs(sum / f64::from(count)))
    };
    mean(mean(-70.0)? - 10.0)
}

/// Samples to each side that a point between two samples is worked out from.
const REACH: usize = 12;

/// The filters that find the points a quarter, a half and three quarters of the way from a sample to
/// the next.
fn between() -> [[f32; 2 * REACH]; 3] {
    [0.25, 0.5, 0.75].map(|part| {
        std::array::from_fn(|n| {
            let distance = n as f64 - (REACH - 1) as f64 - part;
            let window = libm::cos(PI * distance / (2 * REACH) as f64);
            let x = PI * distance;
            (libm::sin(x) / x * window * window) as f32
        })
    })
}

/// The highest point near each sample, between samples too, which is what a player's speaker gets.
/// Where everything around is under `floor`, just the sample.
fn peaks(samples: &[[f32; 2]], floor: f32) -> Vec<f32> {
    let filters = between();
    // No point between samples is higher than the highest sample around it times this.
    let most = filters
        .iter()
        .map(|filter| filter.iter().map(|w| w.abs()).sum::<f32>())
        .fold(1.0, f32::max);
    let level = |sample: &[f32; 2]| sample[0].abs().max(sample[1].abs());
    let mut out: Vec<f32> = samples.iter().map(level).collect();
    const BLOCK: usize = 64;
    for start in (0..samples.len()).step_by(BLOCK) {
        let end = (start + BLOCK).min(samples.len());
        let around = start.saturating_sub(REACH)..(end + REACH).min(samples.len());
        if samples[around].iter().map(level).fold(0.0, f32::max) * most < floor {
            continue;
        }
        for n in start..end {
            for filter in &filters {
                let mut sum = [0.0f32; 2];
                for (k, weight) in filter.iter().enumerate() {
                    if let Some(sample) =
                        (n + k + 1).checked_sub(REACH).and_then(|i| samples.get(i))
                    {
                        sum[0] += sample[0] * weight;
                        sum[1] += sample[1] * weight;
                    }
                }
                let high = level(&sum);
                out[n] = out[n].max(high);
                if let Some(next) = out.get_mut(n + 1) {
                    *next = next.max(high);
                }
            }
        }
    }
    out
}

/// The highest point of the sound, between samples too, where 1 is as loud as a file can hold.
pub fn true_peak(samples: &[[f32; 2]]) -> f32 {
    peaks(samples, 0.0).into_iter().fold(0.0, f32::max)
}

/// Turn it down just around what would go over `ceiling`, in decibels, and nowhere else.
pub fn limit(samples: &mut [[f32; 2]], ceiling: f64) {
    /// How far ahead it looks: 5 milliseconds.
    const AHEAD: usize = RATE as usize / 200;
    let ceiling = factor(ceiling) as f32;
    let needed: Vec<f32> =
        peaks(samples, ceiling).into_iter().map(|peak| (ceiling / peak).min(1.0)).collect();
    if needed.iter().all(|&gain| gain == 1.0) {
        return;
    }
    // The least gain needed within reach of each sample, let go of slowly.
    let recover = 1.0 - libm::exp(-1.0 / (0.08 * f64::from(RATE)));
    let mut lows = VecDeque::new();
    let mut held = 1.0f64;
    let least: Vec<f64> = (0..needed.len() + AHEAD)
        .map(|n| {
            if let Some(&gain) = needed.get(n) {
                while lows.back().is_some_and(|&(_, low)| low >= gain) {
                    lows.pop_back();
                }
                lows.push_back((n, gain));
            }
            while lows.front().is_some_and(|&(at, _)| at + 2 * AHEAD < n) {
                lows.pop_front();
            }
            let low = lows.front().map_or(1.0, |&(_, low)| f64::from(low));
            held = low.min(held + (1.0 - held) * recover);
            held
        })
        .collect();
    // `least[n + AHEAD]` covers AHEAD samples to both sides of `n`, so the mean of all that cover `n`
    // is never more than `n` needs, and it moves without a corner that would click.
    let covering = |n: usize| least[n.min(least.len() - 1)];
    let width = 2 * AHEAD + 1;
    let mut sum: f64 = (0..width).map(covering).sum();
    for (n, sample) in samples.iter_mut().enumerate() {
        let gain = (sum / width as f64) as f32;
        *sample = sample.map(|x| x * gain);
        sum += covering(n + width) - covering(n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hertz: f64, level: f64, seconds: f64) -> Vec<[f32; 2]> {
        let rate = f64::from(RATE);
        let sine = |n: usize| libm::sin(2.0 * PI * hertz * n as f64 / rate + 0.8) * level;
        (0..(seconds * rate) as usize).map(|n| [sine(n) as f32; 2]).collect()
    }

    #[test]
    fn a_reference_tone_measures_what_the_standard_says() {
        // EBU Tech 3341: a 1 kHz tone at -23 dBFS in both channels is -23 LUFS.
        let measured = loudness(&tone(1000.0, factor(-23.0), 20.0)).unwrap();
        assert!((measured + 23.0).abs() < 0.1, "{measured}");
        // Silence around it changes nothing.
        let mut quiet = vec![[0.0; 2]; 480_000];
        quiet.extend(tone(1000.0, factor(-23.0), 20.0));
        assert!((loudness(&quiet).unwrap() - measured).abs() < 0.1);
        assert_eq!(loudness(&vec![[0.0; 2]; 480_000]), None);
        assert_eq!(loudness(&tone(1000.0, 0.5, 0.3)), None);
    }

    #[test]
    fn a_peak_between_samples_is_found() {
        // At a quarter of the rate, no sample falls on the top of the wave.
        let wave: Vec<_> = tone(12_000.0, 1.0, 0.1);
        let sampled = wave.iter().fold(0.0f32, |top, s| top.max(s[0].abs()));
        assert!(sampled < 0.73, "{sampled}");
        assert!((true_peak(&wave[..]) - 1.0).abs() < 0.03);
    }

    #[test]
    fn the_limiter_holds_the_ceiling_and_leaves_the_rest_alone() {
        let mut sound = tone(220.0, 0.5, 2.0);
        for sample in &mut sound[40_000..42_000] {
            *sample = sample.map(|x| x * 6.0);
        }
        let before = sound.clone();
        limit(&mut sound, -1.5);
        assert!(true_peak(&sound) <= factor(-1.4) as f32, "{}", true_peak(&sound));
        assert_eq!(sound[..39_000], before[..39_000]);
        assert!((sound[90_000][0] - before[90_000][0]).abs() < 0.001);
    }
}
