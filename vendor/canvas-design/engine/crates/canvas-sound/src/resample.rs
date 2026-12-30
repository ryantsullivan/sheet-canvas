use std::f64::consts::PI;

use crate::{RATE, Samples};

/// Half the length of the filter, in samples of the source or of the result, whichever are longer.
const HALF: usize = 24;
/// How finely the filter is worked out between two samples.
const STEPS: usize = 512;

/// The same sound at [`RATE`].
///
/// Each sample is found from its number, so nothing adds up over a long recording, and what is above
/// the range of the slower rate is taken out before it can fold back as noise.
pub fn to_rate(source: Samples, rate: u32) -> Samples {
    if rate == RATE || source.is_empty() {
        return source;
    }
    let (rate, out_rate) = (u64::from(rate), u64::from(RATE));
    // Below 1 when the source has more samples: the filter gets longer and cuts lower.
    let cut = (out_rate as f64 / rate as f64).min(1.0) * 0.95;
    let half = (HALF as f64 / cut).ceil() as usize;
    let table: Vec<f32> = (0..=half * STEPS + 1)
        .map(|n| {
            let at = n as f64 / STEPS as f64;
            let across = (at / half as f64).min(1.0);
            // A Blackman window, which lets through less than a ten-thousandth of what it should not.
            let window = 0.42 + 0.5 * libm::cos(PI * across) + 0.08 * libm::cos(2.0 * PI * across);
            let x = PI * at * cut;
            let sinc = if n == 0 { 1.0 } else { libm::sin(x) / x };
            (cut * sinc * window) as f32
        })
        .collect();
    let weight = |distance: f64| {
        let at = distance * STEPS as f64;
        let n = at as usize;
        match table.get(n..n + 2) {
            Some(pair) => pair[0] + (pair[1] - pair[0]) * (at - n as f64) as f32,
            None => 0.0,
        }
    };
    let frames = (source.len() as u64 * out_rate).div_ceil(rate);
    let mut out = Samples::with_capacity(frames as usize);
    for n in 0..frames {
        let whole = (n * rate / out_rate) as usize;
        let part = (n * rate % out_rate) as f64 / out_rate as f64;
        let first = (whole + 1).saturating_sub(half);
        let last = (whole + half + 1).min(source.len());
        let mut sum = [0.0f32; 2];
        for (offset, sample) in source[first.min(last)..last].iter().enumerate() {
            let distance = (first + offset) as f64 - whole as f64 - part;
            let weight = weight(distance.abs());
            sum[0] += sample[0] * weight;
            sum[1] += sample[1] * weight;
        }
        out.push(sum);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hertz: f64, rate: u32, frames: usize) -> Samples {
        (0..frames)
            .map(|n| [libm::sin(2.0 * PI * hertz * n as f64 / f64::from(rate)) as f32 * 0.5; 2])
            .collect()
    }

    #[test]
    fn a_tone_keeps_its_pitch_place_and_level() {
        for rate in [8_000, 22_050, 44_100, 96_000] {
            let out = to_rate(tone(1000.0, rate, rate as usize), rate);
            assert_eq!(out.len(), RATE as usize);
            let wanted = tone(1000.0, RATE, RATE as usize);
            for n in 1000..47_000 {
                let off = (out[n][0] - wanted[n][0]).abs();
                assert!(off < 0.001, "{rate}: {off} at {n}");
            }
        }
    }

    #[test]
    fn what_the_slower_rate_cannot_hold_is_gone() {
        let out = to_rate(tone(30_000.0, 96_000, 96_000), 96_000);
        assert!(out[1000..47_000].iter().all(|s| s[0].abs() < 0.0005));
    }
}
