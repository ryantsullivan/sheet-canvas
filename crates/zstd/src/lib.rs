//! Stands in for the `zstd` crate, which is C code, wherever the `parquet` crate asks for it. Parquet
//! files are often compressed this way. The names and signatures are those of the real crate.
//!
//! Only reading works. Writing gives an error, and nothing in sheet-canvas writes Parquet.

use std::io::{Error, ErrorKind};
use std::ops::RangeInclusive;

pub mod bulk {
    use std::io::{Cursor, Result};
    use std::marker::PhantomData;

    use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder};

    use super::{bad, only_reads};

    /// Uncompressed bytes to hold before they are handed on.
    const STEP: usize = 1 << 20;

    pub struct Decompressor<'a> {
        decoder: FrameDecoder,
        life: PhantomData<&'a ()>,
    }

    impl Decompressor<'static> {
        pub fn new() -> Result<Self> {
            Ok(Self { decoder: FrameDecoder::new(), life: PhantomData })
        }
    }

    impl Decompressor<'_> {
        /// Writes what `source` holds at the cursor's place, and gives its length. Like the real one it
        /// never goes past the buffer's capacity, so a small file cannot fill the memory.
        pub fn decompress_to_buffer(
            &mut self,
            mut source: &[u8],
            destination: &mut Cursor<&mut Vec<u8>>,
        ) -> Result<usize> {
            let start = destination.position() as usize;
            let out = &mut **destination.get_mut();
            out.truncate(start);
            let most = out.capacity();
            let fits = |more: usize, out: &Vec<u8>| match out.len() + more <= most {
                true => Ok(()),
                false => Err(bad("it holds more than it says it does")),
            };
            while !source.is_empty() {
                self.decoder.init(&mut source).map_err(bad)?;
                while !self.decoder.is_finished() {
                    let step = BlockDecodingStrategy::UptoBytes(STEP);
                    self.decoder.decode_blocks(&mut source, step).map_err(bad)?;
                    fits(self.decoder.can_collect(), out)?;
                    self.decoder.collect_to_writer(&mut *out)?;
                }
                // What the window held back until the end.
                fits(self.decoder.can_collect(), out)?;
                self.decoder.collect_to_writer(&mut *out)?;
                let sums =
                    (self.decoder.get_checksum_from_data(), self.decoder.get_calculated_checksum());
                if let (Some(given), Some(found)) = sums
                    && given != found
                {
                    return Err(bad("the checksum does not match"));
                }
            }
            let written = out.len() - start;
            destination.set_position((start + written) as u64);
            Ok(written)
        }
    }

    pub struct Compressor<'a>(PhantomData<&'a ()>);

    impl Compressor<'static> {
        pub fn new(_level: i32) -> Result<Self> {
            Ok(Self(PhantomData))
        }
    }

    impl Compressor<'_> {
        pub fn compress_to_buffer(
            &mut self,
            _source: &[u8],
            _destination: &mut Cursor<&mut Vec<u8>>,
        ) -> Result<usize> {
            Err(only_reads())
        }
    }
}

pub mod zstd_safe {
    /// The real one reads the frame's header. Parquet gives the size itself, so nobody needs it.
    pub fn get_frame_content_size(_source: &[u8]) -> Result<Option<u64>, std::io::Error> {
        Ok(None)
    }

    pub fn compress_bound(length: usize) -> usize {
        length
    }
}

pub fn compression_level_range() -> RangeInclusive<i32> {
    1..=22
}

fn bad(why: impl ToString) -> Error {
    Error::new(ErrorKind::InvalidData, format!("the zstd data does not read: {}", why.to_string()))
}

fn only_reads() -> Error {
    Error::new(ErrorKind::Unsupported, "this build reads zstd and does not write it")
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::bulk::{Compressor, Decompressor};

    /// "hello hello hello hello hello\n" from the zstd command, with its checksum.
    const HELLO: &[u8] = include_bytes!("../tests/hello.zst");

    #[test]
    fn a_frame_is_added_at_the_cursor() {
        let mut out = b"before".to_vec();
        out.reserve(30);
        let mut cursor = Cursor::new(&mut out);
        cursor.set_position(6);
        let mut decoder = Decompressor::new().unwrap();
        assert_eq!(decoder.decompress_to_buffer(HELLO, &mut cursor).unwrap(), 30);
        assert_eq!(cursor.position(), 36);
        assert_eq!(out, b"beforehello hello hello hello hello\n");
    }

    #[test]
    fn it_never_writes_more_than_there_is_room_for() {
        let mut out = Vec::with_capacity(20);
        let mut decoder = Decompressor::new().unwrap();
        let why = decoder.decompress_to_buffer(HELLO, &mut Cursor::new(&mut out)).unwrap_err();
        assert!(why.to_string().contains("more than it says"), "{why}");
    }

    #[test]
    fn damage_is_an_error() {
        let mut decoder = Decompressor::new().unwrap();
        let mut broken = HELLO.to_vec();
        *broken.last_mut().unwrap() ^= 1;
        for source in [&broken[..], &HELLO[..HELLO.len() - 8], b"not zstd"] {
            let mut out = Vec::with_capacity(100);
            assert!(decoder.decompress_to_buffer(source, &mut Cursor::new(&mut out)).is_err());
        }
        let mut out = Vec::new();
        assert!(
            Compressor::new(1)
                .unwrap()
                .compress_to_buffer(b"x", &mut Cursor::new(&mut out))
                .is_err()
        );
    }
}
