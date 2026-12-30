//! `canvas-calc` for a canvas page. `src/calc` in this repository is the TypeScript that loads it.
//!
//! Build it for `wasm32-wasip1`, not `wasm32-unknown-unknown`: there IronCalc needs a bindings
//! generator and its own JavaScript for the clock, time zones and random numbers, while on WASI it is
//! the code the native engine runs, and the page supplies only a clock and a source of randomness.
//!
//! The interface is plain memory and JSON: call `alloc` for a buffer, write a UTF-8 request into it,
//! call `call`, read the answer from the pointer and length packed into the result (pointer in the
//! high 32 bits), and give both buffers back with `dealloc`. [`canvas_calc::wire`] has the requests.
//! One instance holds one workbook.

use std::cell::RefCell;

use canvas_calc::wire::Session;

thread_local! {
    static SESSION: RefCell<Session> = RefCell::default();
}

/// A buffer of `len` bytes for the page to write a request into.
#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast()
}

/// Give a buffer back.
///
/// # Safety
/// `ptr` and `len` must come from `alloc`, or from the result of `call`, and be given back once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dealloc(ptr: *mut u8, len: usize) {
    // SAFETY: both `alloc` and `call` hand out boxed slices of exactly this length.
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
}

/// Answer the request in a buffer.
///
/// # Safety
/// `ptr` must point to `len` bytes that were written after `alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn call(ptr: *const u8, len: usize) -> u64 {
    // SAFETY: promised by the caller.
    let request = unsafe { std::slice::from_raw_parts(ptr, len) };
    let answer = SESSION
        .with_borrow_mut(|session| session.answer(&String::from_utf8_lossy(request)))
        .into_bytes()
        .into_boxed_slice();
    let len = answer.len() as u64;
    let ptr = Box::into_raw(answer).cast::<u8>() as usize as u64;
    ptr << 32 | len
}
