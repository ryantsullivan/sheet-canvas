use std::fs::File;
use std::path::{Component, Path, PathBuf};

use opus_decoder::OpusDecoder;
use symphonia::core::audio::{Channels, Position};
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::packet::Packet;
use symphonia::core::units::{TimeBase, Timestamp};

use crate::resample::to_rate;
use crate::{LONGEST, RATE, Samples, mp4};

/// A clip's folder, which recordings are read from and never from outside it.
pub struct Folder {
    path: PathBuf,
}

impl Folder {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Read a recording by its path in the folder. An error is a sentence for the person.
    pub fn read(&self, src: &str) -> Result<Samples, String> {
        let inside = Path::new(src).components().all(|part| matches!(part, Component::Normal(_)));
        if src.is_empty() || !inside {
            return Err(format!("`{src}` is not a path in the clip's folder."));
        }
        let missing = |_| format!("There is no file `{src}` in the clip's folder.");
        let path = self.path.join(src).canonicalize().map_err(missing)?;
        // A link can lead out of the folder.
        if !path.starts_with(self.path.canonicalize().map_err(missing)?) {
            return Err(format!("`{src}` leads out of the clip's folder."));
        }
        read(&path).map_err(|why| format!("`{src}` {why}"))
    }
}

/// The sound of a recording or a video, at [`RATE`]. An error reads on from the file's name.
pub fn read(path: &Path) -> Result<Samples, String> {
    // Not a pipe or a device, which might never end.
    if !path.is_file() {
        return Err("is not a file.".into());
    }
    let open = || File::open(path).map_err(|e| format!("cannot be read: {e}."));
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let stream = MediaSourceStream::new(Box::new(open()?), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(&hint, stream, FormatOptions::default(), MetadataOptions::default())
        .map_err(|_| "is not a sound or video file that can be read.")?;
    let track = format.default_track(TrackType::Audio).ok_or("has no sound.")?;
    let params = track.codec_params.as_ref().and_then(|p| p.audio());
    let mut decoder = Decoder::new(params.ok_or(UNKNOWN)?)?;
    let (id, base) = (track.id, track.time_base);
    // What an Opus file starts with is not meant to be heard, and its times count it.
    let lead = track.delay.filter(|_| matches!(decoder, Decoder::Opus { .. })).unwrap_or(0);
    let mut shift = -f64::from(lead) / f64::from(RATE);
    // A piece of a broadcast counts from when that began. In a video, a late start is meant.
    let video = path.extension().is_some_and(|e| e == "ogv" || e == "ogm");
    if format.format_info().short_name == "ogg" && !video {
        let start = base.and_then(|base| base.calc_time(track.start_ts));
        shift -= start.map_or(0.0, |start| start.as_secs_f64().max(0.0));
    }
    // Only an MP4 or MOV file has the boxes this looks for.
    let edits = mp4::edits(&mut open()?, id);

    let mut sound = Placed::default();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Err(Error::ResetRequired) => {
                return Err("is several recordings in one file. Save them as one.".into());
            }
            // A recording that was cut off, by a crash or a full disk, plays as far as it goes.
            Ok(None) | Err(_) => break,
        };
        if packet.track_id == id {
            sound.add(&packet, base, shift, &mut decoder)?;
        }
    }
    if sound.samples.is_empty() {
        return Err("has no sound that can be read.".into());
    }
    let samples = match edits {
        Some(edits) => cut(sound.samples, sound.rate, &edits)?,
        None => sound.samples,
    };
    Ok(to_rate(samples, sound.rate))
}

/// What is heard of a recording after its edits.
fn cut(samples: Samples, rate: u32, edits: &[mp4::Edit]) -> Result<Samples, String> {
    let most = LONGEST as usize * rate as usize;
    // The cast takes a number that is too large for the largest there is.
    let count = |seconds: f64| (seconds * f64::from(rate)).round() as usize;
    let mut out = Samples::new();
    for (n, edit) in edits.iter().enumerate() {
        let from = edit.from.map_or(samples.len(), count).min(samples.len());
        let heard = &samples[from..];
        let long = edit.long.map_or(if edit.from.is_some() { heard.len() } else { 0 }, count);
        // The last one can end before its length says. The others keep what follows in time.
        let len = if n + 1 == edits.len() { long.min(heard.len()) } else { long };
        if len > most - out.len() {
            return Err(TOO_LONG.into());
        }
        out.extend(&heard[..len.min(heard.len())]);
        out.resize(out.len() + len - len.min(heard.len()), [0.0; 2]);
    }
    if out.is_empty() { Err("has no sound that is played.".into()) } else { Ok(out) }
}

const TOO_LONG: &str = "is longer than 20 minutes.";
const _: () = assert!(LONGEST == 20 * 60);

const UNKNOWN: &str = "has sound in a format that cannot be read. Save it as WAV or MP3, or in stereo as AAC-LC or Opus.";

/// What has been read so far, each part where its time says.
#[derive(Default)]
struct Placed {
    rate: u32,
    samples: Samples,
    /// Samples that come before the start and are still to be dropped.
    before: usize,
    started: bool,
    /// The packet before could not be read.
    lost: bool,
}

impl Placed {
    fn add(
        &mut self,
        packet: &Packet,
        base: Option<TimeBase>,
        shift: f64,
        decoder: &mut Decoder,
    ) -> Result<(), String> {
        let Some((rate, part)) = decoder.decode(packet) else {
            // It is damaged. The time of the next one says how much is missing.
            self.lost = true;
            return Ok(());
        };
        if part.is_empty() {
            return Ok(());
        }
        if !RATES.contains(&rate) {
            return Err(format!("says it has {rate} samples a second, which cannot be right."));
        }
        if !self.started {
            self.rate = rate;
        } else if rate != self.rate {
            return Err("changes its sample rate halfway, which cannot be read.".into());
        }
        // What was trimmed from the start of a packet is part of its time.
        let from = packet.pts.get().saturating_add_unsigned(packet.trim_start.get());
        let at = base.and_then(|base| base.calc_time(Timestamp::new(from)));
        let at = at.map(|time| ((time.as_secs_f64() + shift) * f64::from(rate)).round() as i64);
        let have = self.samples.len() as i64 - self.before as i64;
        // Times are rounded in some formats, so only a gap that can be heard is one. It is silence, such
        // as from a recorder that was paused, and keeps the rest in time with the picture.
        let least = if self.lost { 0 } else { i64::from(rate / 20) };
        self.lost = false;
        let gap = match at {
            Some(at) if !self.started => at,
            Some(at) if at - have > least => at - have,
            _ => 0,
        };
        self.started = true;
        let most = LONGEST as usize * rate as usize;
        if gap > most as i64 || self.samples.len() + gap.max(0) as usize + part.len() > most {
            return Err(TOO_LONG.into());
        }
        if gap < 0 {
            self.before = gap.unsigned_abs() as usize;
        } else {
            // What is missing before the start needs no silence.
            let dropped = self.before.min(gap as usize);
            self.before -= dropped;
            self.samples.resize(self.samples.len() + gap as usize - dropped, [0.0; 2]);
        }
        let drop = self.before.min(part.len());
        self.before -= drop;
        self.samples.extend(&part[drop..]);
        Ok(())
    }
}

/// The sample rates that recordings have, and then some.
const RATES: std::ops::RangeInclusive<u32> = 4_000..=768_000;

enum Decoder {
    Symphonia(Box<dyn AudioDecoder>),
    Opus { decoder: Box<OpusDecoder>, channels: usize },
}

impl Decoder {
    fn new(params: &AudioCodecParameters) -> Result<Self, String> {
        if params.codec == CODEC_ID_OPUS {
            let channels = params.channels.as_ref().map_or(2, Channels::count);
            let decoder = OpusDecoder::new(RATE, channels).map_err(|_| UNKNOWN)?;
            return Ok(Self::Opus { decoder: Box::new(decoder), channels });
        }
        symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map(Self::Symphonia)
            .map_err(|_| UNKNOWN.into())
    }

    /// The sample rate and samples of a packet. `None` when it is damaged.
    fn decode(&mut self, packet: &Packet) -> Option<(u32, Samples)> {
        match self {
            Self::Symphonia(decoder) => match decoder.decode(packet) {
                Ok(buffer) => {
                    let (rate, sides) = (buffer.spec().rate(), sides(buffer.spec().channels()));
                    let mut flat: Vec<f32> = Vec::new();
                    buffer.copy_to_vec_interleaved(&mut flat);
                    let part = flat.chunks_exact(sides.len().max(1));
                    Some((rate, part.map(|s| to_stereo(s, &sides)).collect()))
                }
                Err(Error::ResetRequired) => {
                    decoder.reset();
                    None
                }
                Err(_) => None,
            },
            Self::Opus { decoder, channels } => {
                let mut flat = vec![0.0f32; decoder.max_frame_size_per_channel() * *channels];
                let frames = decoder.decode_float(&packet.data, &mut flat, false).ok()?;
                let start = (packet.trim_start.get() as usize).min(frames);
                let end = frames.saturating_sub(packet.trim_end.get() as usize).max(start);
                let part = &flat[start * *channels..end * *channels];
                Some((
                    RATE,
                    part.chunks_exact(*channels).map(|s| [s[0], s[*channels - 1]]).collect(),
                ))
            }
        }
    }
}

/// How much of each channel goes to the left and to the right.
fn sides(channels: &Channels) -> Vec<[f32; 2]> {
    const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let count = channels.count();
    match (count, channels) {
        (1, _) => vec![[1.0; 2]],
        (2, _) => vec![[1.0, 0.0], [0.0, 1.0]],
        (_, Channels::Positioned(places)) => places
            .iter()
            .map(|place| match place {
                Position::FRONT_LEFT => [1.0, 0.0],
                Position::FRONT_RIGHT => [0.0, 1.0],
                Position::FRONT_CENTER => [HALF; 2],
                Position::REAR_LEFT | Position::SIDE_LEFT => [HALF, 0.0],
                Position::REAR_RIGHT | Position::SIDE_RIGHT => [0.0, HALF],
                // The low channel and those above are left out, as a stereo player does.
                _ => [0.0; 2],
            })
            .collect(),
        // Nothing says where they were, so each is in the middle.
        _ => vec![[1.0 / count as f32; 2]; count],
    }
}

fn to_stereo(sample: &[f32], sides: &[[f32; 2]]) -> [f32; 2] {
    let mut out = [0.0; 2];
    for (x, side) in sample.iter().zip(sides) {
        out[0] += x * side[0];
        out[1] += x * side[1];
    }
    out
}
