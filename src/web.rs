//! The interface of the WebAssembly module, written by hand: numbers in, one pointer out.
//!
//! A panic ends as a trap. The page must then say that the file could not be checked, and must
//! not use the same instance again.
use crate::output::{as_json, as_text, as_view};
use crate::{Limits, check, check_with_sketches};

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    /// Fills memory with random bytes from the browser.
    fn random(at: *mut u8, len: usize);
}

/// lopdf asks for random bytes while it checks a password, to fill a part of a value that it does
/// not compare. They are real ones all the same, so that nothing depends on that.
#[unsafe(no_mangle)]
unsafe extern "Rust" fn __getrandom_v03_custom(
    at: *mut u8,
    len: usize,
) -> Result<(), getrandom::Error> {
    // SAFETY: getrandom passes a range that may be written. If the host fails, it throws.
    unsafe { random(at, len) };
    Ok(())
}

/// Room for `len` bytes, which the host fills before it calls [`run`].
#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    Box::leak(vec![0u8; len].into_boxed_slice()).as_mut_ptr()
}

/// Checks a file. `mode` selects the output: 0 for the page, 1 for the page with the visible words
/// in the drawing, 2 for the same JSON as the command line, 3 for the same text.
///
/// Returns the address of a little-endian `u32` length, followed by that many bytes of UTF-8.
///
/// # Safety
/// Both ranges must come from [`alloc`], be filled, and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn run(
    file: *mut u8,
    file_len: usize,
    name: *mut u8,
    name_len: usize,
    mode: u32,
) -> *const u8 {
    // SAFETY: promised by the caller.
    let take = |at, len| unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(at, len)) };
    let data: Box<[u8]> = take(file, file_len);
    let name = String::from_utf8_lossy(&take(name, name_len)).into_owned();
    let limits = Limits::default();
    let text = match mode {
        0 | 1 => {
            let (report, sketches) = check_with_sketches(&data, &limits);
            as_view(&report, &sketches, mode == 1)
        }
        2 => as_json(&name, &check(&data, &limits)),
        _ => as_text(&name, &check(&data, &limits)),
    };
    let mut out = (text.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(text.as_bytes());
    Box::leak(out.into_boxed_slice()).as_ptr()
}
