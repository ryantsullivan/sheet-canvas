use crate::{RATE, Samples, sample_at};

/// The mixed sound of a clip, or of a part of one.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub samples: Samples,
    pub(crate) fps: u32,
}

impl Track {
    /// The sound of `frames` frames from frame `first`. It is cut from the mix, so a scene sounds on
    /// its own just as it does in the clip.
    pub fn part(&self, first: u64, frames: u64) -> Track {
        let at = |frame| (sample_at(frame, self.fps) as usize).min(self.samples.len());
        let samples = self.samples[at(first)..at(first.saturating_add(frames))].to_vec();
        Track { samples, fps: self.fps }
    }

    /// A WAV file: 16 bits, stereo, 48,000 samples a second.
    pub fn to_wav(&self) -> Vec<u8> {
        const FRAME: u32 = 4;
        let size = self.samples.len() as u32 * FRAME;
        let mut out = Vec::with_capacity(44 + size as usize);
        out.extend(b"RIFF");
        out.extend((36 + size).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        // Plain samples, two channels.
        out.extend([1u16, 2].map(u16::to_le_bytes).concat());
        out.extend([RATE, RATE * FRAME].map(u32::to_le_bytes).concat());
        out.extend([FRAME as u16, 16].map(u16::to_le_bytes).concat());
        out.extend(b"data");
        out.extend(size.to_le_bytes());
        for sample in self.samples.iter().flatten() {
            out.extend(((sample * 32767.0).round() as i16).to_le_bytes());
        }
        out
    }
}
