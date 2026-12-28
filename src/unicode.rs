use std::ffi::c_void;
use std::path::{Path, PathBuf};

pub const UTF8: [(&str, &str); 1] = [("LC_ALL", "en_US.UTF-8")];

const ENCODING: u32 = 0x0800_0100;
const DECOMPOSED: isize = 0;
const COMPOSED: isize = 2;

#[repr(C)]
struct Range {
    location: isize,
    length: isize,
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithBytes(
        allocator: *const c_void,
        bytes: *const u8,
        length: isize,
        encoding: u32,
        external: u8,
    ) -> *const c_void;
    fn CFStringCreateMutableCopy(
        allocator: *const c_void,
        most: isize,
        text: *const c_void,
    ) -> *mut c_void;
    fn CFStringNormalize(text: *mut c_void, form: isize);
    fn CFStringGetLength(text: *const c_void) -> isize;
    fn CFStringGetBytes(
        text: *const c_void,
        range: Range,
        encoding: u32,
        loss: u8,
        external: u8,
        buffer: *mut u8,
        most: isize,
        used: *mut isize,
    ) -> isize;
    fn CFRelease(object: *const c_void);
}

fn bytes_of(text: *const c_void) -> Vec<u8> {
    let length = unsafe { CFStringGetLength(text) };
    let mut out = vec![0; length as usize * 3];
    let mut used = 0;
    let range = Range {
        location: 0,
        length,
    };
    unsafe {
        CFStringGetBytes(
            text,
            range,
            ENCODING,
            0,
            0,
            out.as_mut_ptr(),
            out.len() as isize,
            &mut used,
        )
    };
    out.truncate(used as usize);
    out
}

fn normalized(text: &str, form: isize) -> Option<String> {
    let none = std::ptr::null();
    unsafe {
        let given = CFStringCreateWithBytes(none, text.as_ptr(), text.len() as isize, ENCODING, 0);
        if given.is_null() {
            return None;
        }
        let copy = CFStringCreateMutableCopy(none, 0, given);
        CFRelease(given);
        if copy.is_null() {
            return None;
        }
        CFStringNormalize(copy, form);
        let bytes = bytes_of(copy);
        CFRelease(copy);
        String::from_utf8(bytes).ok()
    }
}

fn in_form(text: &str, form: isize) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    normalized(text, form).unwrap_or_else(|| text.to_string())
}

pub fn composed(text: &str) -> String {
    in_form(text, COMPOSED)
}

pub fn decomposed(text: &str) -> String {
    in_form(text, DECOMPOSED)
}

pub fn folded(path: &Path) -> PathBuf {
    PathBuf::from(composed(&path.to_string_lossy()).to_lowercase())
}

pub fn same(a: &str, b: &str) -> bool {
    a == b || composed(a) == composed(b)
}
