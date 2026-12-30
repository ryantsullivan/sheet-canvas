//! Tells whether a picture can be drawn, with the readers that resvg uses. It leaves out one that
//! cannot, and says so only in a log.

use std::io::Cursor;

use resvg::tiny_skia::Pixmap;

/// Whether the file can be read to its end. What is not a raster image is for resvg to judge.
pub(crate) fn is_whole(data: &[u8]) -> bool {
    match data.get(..4) {
        Some([0x89, b'P', b'N', b'G']) => Pixmap::decode_png(data).is_ok(),
        Some([0xFF, 0xD8, ..]) => zune_jpeg::JpegDecoder::new(Cursor::new(data)).decode().is_ok(),
        Some(b"GIF8") => {
            let reader = gif::DecodeOptions::new().read_info(data);
            reader.is_ok_and(|mut gif| gif.read_next_frame().is_ok_and(|frame| frame.is_some()))
        }
        Some(b"RIFF") => webp(data).is_some(),
        _ => true,
    }
}

fn webp(data: &[u8]) -> Option<()> {
    let mut reader = image_webp::WebPDecoder::new(Cursor::new(data)).ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    reader.read_image(&mut pixels).ok()
}
