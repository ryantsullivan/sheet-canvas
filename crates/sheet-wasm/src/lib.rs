//! The live workbook for the canvas page: `sheet_live::page` with the shared calculation, the code
//! that the server runs too. `canvas/src/live/module.ts` loads it.
//!
//! Build it for `wasm32-wasip1`, as the calculation needs. The interface is plain memory: call `alloc`
//! for a buffer, write a request into it, call `call`, read the answer from the pointer and length
//! packed into the result (pointer in the high 32 bits), and give both buffers back with `dealloc`.
//! Requests and answers are JSON, except document updates: `receive` takes one as bytes, and `send`
//! gives the person's next change as bytes. One instance holds one workbook.

mod page;

use std::cell::RefCell;

use page::Workbook;

thread_local! {
    static WORKBOOK: RefCell<Workbook> = RefCell::default();
}

/// A buffer of `len` bytes for the page to write into.
#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast()
}

/// Give a buffer back.
///
/// # Safety
/// `ptr` and `len` must come from `alloc`, or from the result of a call, and be given back once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dealloc(ptr: *mut u8, len: usize) {
    // SAFETY: every buffer that is handed out is a boxed slice of exactly this length.
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
}

fn hand_out(bytes: Vec<u8>) -> u64 {
    let bytes = bytes.into_boxed_slice();
    let len = bytes.len() as u64;
    let ptr = Box::into_raw(bytes).cast::<u8>() as usize as u64;
    ptr << 32 | len
}

/// Answer the request in a buffer.
///
/// # Safety
/// `ptr` must point to `len` bytes that were written after `alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn call(ptr: *const u8, len: usize) -> u64 {
    // SAFETY: promised by the caller.
    let request = unsafe { std::slice::from_raw_parts(ptr, len) };
    hand_out(WORKBOOK.with_borrow_mut(|workbook| workbook.answer(request)).into_bytes())
}

/// Take in a document update from the server. When `restart` is not 0, it is the whole document of a
/// new connection, and the answer says what of the person's was left out.
///
/// # Safety
/// `ptr` must point to `len` bytes that were written after `alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn receive(ptr: *const u8, len: usize, restart: u32) -> u64 {
    // SAFETY: promised by the caller.
    let update = unsafe { std::slice::from_raw_parts(ptr, len) };
    let answer = WORKBOOK.with_borrow_mut(|workbook| workbook.receive(update, restart != 0));
    hand_out(answer.into_bytes())
}

/// The person's next change for the server, as a document update. Empty when there is none.
#[unsafe(no_mangle)]
pub extern "C" fn send() -> u64 {
    hand_out(WORKBOOK.with_borrow_mut(Workbook::send).unwrap_or_default())
}
