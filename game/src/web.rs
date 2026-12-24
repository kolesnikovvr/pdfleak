//! The interface to the page: one string in; a length and that many bytes out.

/// Room for `len` bytes, to be filled before [`game`] is called.
#[unsafe(no_mangle)]
pub extern "C" fn game_alloc(len: usize) -> *mut u8 {
    Box::leak(vec![0u8; len].into_boxed_slice()).as_mut_ptr()
}

/// `what`: 0 describes all files, 1 judges a state, 2 returns its PDF.
///
/// # Safety
/// The range must come from [`game_alloc`], be filled, and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn game(what: u32, at: *mut u8, len: usize) -> *const u8 {
    // SAFETY: promised by the caller.
    let raw = unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(at, len)) };
    let request = String::from_utf8_lossy(&raw);
    let bytes = match what {
        0 => crate::describe().to_string().into_bytes(),
        1 => crate::release(&request).to_string().into_bytes(),
        _ => crate::file(&request),
    };
    let mut out = (bytes.len() as u32).to_le_bytes().to_vec();
    out.extend(bytes);
    Box::leak(out.into_boxed_slice()).as_ptr()
}
