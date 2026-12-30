//! Takumi links libwebp, which is C, only to write WebP files. The engine draws PNG, so this has the
//! names Takumi's writer needs and refuses at the first of them: nothing else here is ever called.
//! WebP pictures inside a design are read by `canvas-look` itself.
#![allow(non_camel_case_types, non_snake_case, clippy::missing_safety_doc)]

use std::ffi::c_void;

#[derive(Clone, Copy)]
pub enum WebPPreset {
    WEBP_PRESET_TEXT,
}

#[derive(Debug, Clone, Copy)]
pub enum WebPEncodingError {
    VP8_ENC_ERROR_BAD_DIMENSION,
}

pub struct WebPConfig {
    pub lossless: i32,
    pub method: i32,
    pub thread_level: i32,
}

impl WebPConfig {
    pub fn new_with_preset(_: WebPPreset, _: f32) -> Result<Self, ()> {
        Err(())
    }
}

pub type WebPWriterFunction =
    Option<unsafe extern "C" fn(*const u8, usize, *const WebPPicture) -> i32>;

pub struct WebPPicture {
    pub width: i32,
    pub height: i32,
    pub use_argb: i32,
    pub writer: WebPWriterFunction,
    pub custom_ptr: *mut c_void,
    pub error_code: WebPEncodingError,
}

impl WebPPicture {
    pub fn new() -> Result<Self, ()> {
        Err(())
    }
}

#[repr(C)]
pub struct WebPMemoryWriter {
    pub mem: *mut u8,
    pub size: usize,
}

pub unsafe fn WebPValidateConfig(_: *const WebPConfig) -> i32 {
    0
}
pub unsafe fn WebPPictureImportRGBA(_: *mut WebPPicture, _: *const u8, _: i32) -> i32 {
    0
}
pub unsafe fn WebPPictureFree(_: *mut WebPPicture) {}
pub unsafe fn WebPMemoryWriterInit(writer: *mut WebPMemoryWriter) {
    // SAFETY: the caller passes a place for a writer.
    unsafe { writer.write(WebPMemoryWriter { mem: std::ptr::null_mut(), size: 0 }) }
}
pub unsafe fn WebPMemoryWriterClear(_: *mut WebPMemoryWriter) {}
pub unsafe extern "C" fn WebPMemoryWrite(_: *const u8, _: usize, _: *const WebPPicture) -> i32 {
    0
}
pub unsafe fn WebPEncode(_: *const WebPConfig, _: *mut WebPPicture) -> i32 {
    0
}
