//! Which parts of its sound an MP4 or MOV file plays, which its edit list says and the reader leaves
//! out. Without it, the sound of many videos is late, and what a phone trimmed off is heard again.

use std::io::{Read, Seek, SeekFrom};

/// Boxes inside each other to look through, and boxes to look at in one place.
const MOST: usize = 10_000;
/// The largest box that is read whole.
const LARGEST: u64 = 1 << 20;

/// One stretch of what is heard, in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edit {
    /// Where in the recorded sound it starts. `None` is silence.
    pub from: Option<f64>,
    /// `None` is to the end of what was recorded.
    pub long: Option<f64>,
}

/// What of the sound of track `id` is heard, in order. `None` when the file does not say, and all of it
/// is.
pub fn edits<R: Read + Seek>(file: &mut R, id: u32) -> Option<Vec<Edit>> {
    let end = file.seek(SeekFrom::End(0)).ok()?;
    let (start, end) = boxes(file, 0, end)?.into_iter().find(|b| b.0 == *b"moov").map(|b| b.1)?;
    let movie = boxes(file, start, end)?;
    let clock = u32_at(&read(file, find(&movie, b"mvhd")?)?, 12, 20)?;
    for (_, (start, end)) in movie.into_iter().filter(|b| b.0 == *b"trak") {
        let track = boxes(file, start, end)?;
        if u32_at(&read(file, find(&track, b"tkhd")?)?, 12, 20)? != id {
            continue;
        }
        let media = find(&track, b"mdia")?;
        let media = boxes(file, media.0, media.1)?;
        let own_clock = u32_at(&read(file, find(&media, b"mdhd")?)?, 12, 20)?;
        let edits = find(&track, b"edts")?;
        let edits = boxes(file, edits.0, edits.1)?;
        let list = read(file, find(&edits, b"elst")?)?;
        return parse(&list, f64::from(clock), f64::from(own_clock));
    }
    None
}

/// Read an edit list, whose lengths count in the ticks of the film and whose places in those of the sound.
fn parse(list: &[u8], clock: f64, own_clock: f64) -> Option<Vec<Edit>> {
    let count = u32::from_be_bytes(list.get(4..8)?.try_into().ok()?) as usize;
    let wide = *list.first()? == 1;
    let edits = list[8..].chunks_exact(if wide { 20 } else { 12 }).take(count).map(|entry| {
        let (long, from) = if wide {
            let long = u64::from_be_bytes(entry[..8].try_into().ok()?);
            (long, i64::from_be_bytes(entry[8..16].try_into().ok()?))
        } else {
            let long = u32::from_be_bytes(entry[..4].try_into().ok()?);
            (u64::from(long), i64::from(i32::from_be_bytes(entry[4..8].try_into().ok()?)))
        };
        // A file that is written as it is recorded cannot know its length, and says 0.
        Some(Edit {
            from: (from >= 0).then_some(from as f64 / own_clock),
            long: (long > 0).then_some(long as f64 / clock),
        })
    });
    let edits: Vec<Edit> = edits.collect::<Option<_>>()?;
    (clock > 0.0 && own_clock > 0.0 && edits.iter().any(|edit| edit.from.is_some()))
        .then_some(edits)
}

type Place = (u64, u64);

/// The boxes from `at` to `end`: their names, and where what is in them starts and ends.
fn boxes<R: Read + Seek>(file: &mut R, mut at: u64, end: u64) -> Option<Vec<([u8; 4], Place)>> {
    let mut found = Vec::new();
    while at + 8 <= end && found.len() < MOST {
        file.seek(SeekFrom::Start(at)).ok()?;
        let mut head = [0; 8];
        file.read_exact(&mut head).ok()?;
        let name = [head[4], head[5], head[6], head[7]];
        let (size, start) = match u32::from_be_bytes(head[..4].try_into().ok()?) {
            0 => (end - at, at + 8),
            1 => {
                let mut wide = [0; 8];
                file.read_exact(&mut wide).ok()?;
                (u64::from_be_bytes(wide), at + 16)
            }
            size => (u64::from(size), at + 8),
        };
        // A recording that was cut off ends in the middle of a box.
        let Some(next) = at.checked_add(size).filter(|&next| next >= start && next <= end) else {
            break;
        };
        found.push((name, (start, next)));
        at = next;
    }
    Some(found)
}

fn find(boxes: &[([u8; 4], Place)], name: &[u8; 4]) -> Option<Place> {
    boxes.iter().find(|b| b.0 == *name).map(|b| b.1)
}

fn read<R: Read + Seek>(file: &mut R, (start, end): Place) -> Option<Vec<u8>> {
    let mut out = vec![0; usize::try_from(end - start).ok().filter(|&n| n as u64 <= LARGEST)?];
    file.seek(SeekFrom::Start(start)).ok()?;
    file.read_exact(&mut out).ok()?;
    Some(out)
}

/// The number at `narrow` in a box, or at `wide` in the version of it with longer times.
fn u32_at(bytes: &[u8], narrow: usize, wide: usize) -> Option<u32> {
    let at = if *bytes.first()? == 1 { wide } else { narrow };
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}
