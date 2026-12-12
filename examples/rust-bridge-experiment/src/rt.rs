use std::alloc::{alloc, dealloc, handle_alloc_error, realloc, Layout};

#[link(wasm_import_module = "tw:table")]
unsafe extern "C" {
    #[link_name = "free"]
    fn table_free(base: i32, n: i32);
    #[link_name = "dup"]
    fn table_dup(slot: i32) -> i32;
}

#[link(wasm_import_module = "tw:ret")]
unsafe extern "C" {
    #[link_name = "i32"]
    pub fn ret_i32() -> i32;
    #[link_name = "i64"]
    pub fn ret_i64() -> i64;
    #[link_name = "f32"]
    pub fn ret_f32() -> f32;
    #[link_name = "f64"]
    pub fn ret_f64() -> f64;
    #[link_name = "push:i32"]
    pub fn push_i32(v: i32);
    #[link_name = "push:i64"]
    pub fn push_i64(v: i64);
    #[link_name = "push:f32"]
    pub fn push_f32(v: f32);
    #[link_name = "push:f64"]
    pub fn push_f64(v: f64);
}

#[link(wasm_import_module = "tw:unbox")]
unsafe extern "C" {
    #[link_name = "str"]
    fn unbox_str(slot: i32) -> i32;
}

/// An owned slot of the bridge's externref table. Slot 0 is null, and
/// freeing it, or a constant's slot, does nothing.
pub struct Ref(i32);

impl Ref {
    /// # Safety
    /// `slot` is one the caller owns.
    pub unsafe fn from_raw(slot: i32) -> Ref {
        Ref(slot)
    }

    /// # Safety
    /// `slot` is null or one the caller owns.
    pub unsafe fn from_raw_opt(slot: i32) -> Option<Ref> {
        (slot != 0).then_some(Ref(slot))
    }

    pub fn raw(&self) -> i32 {
        self.0
    }

    pub fn into_raw(self) -> i32 {
        let slot = self.0;
        std::mem::forget(self);
        slot
    }
}

impl Clone for Ref {
    fn clone(&self) -> Ref {
        Ref(unsafe { table_dup(self.0) })
    }
}

impl Drop for Ref {
    fn drop(&mut self) {
        unsafe { table_free(self.0, 1) }
    }
}

/// Any JS value.
#[derive(Clone)]
pub struct Any(pub Ref);

/// What a member with `throws` threw: the arm of its enum the bridge
/// mapped the JS error to, and the error's message.
#[derive(Debug)]
pub struct Error {
    pub arm: i32,
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

pub fn opt_raw(r: Option<&Ref>) -> i32 {
    r.map_or(0, Ref::raw)
}

pub fn opt_ptr(s: Option<&str>) -> i32 {
    s.map_or(0, |s| s.as_ptr() as i32)
}

pub fn opt_len(s: Option<&str>) -> i32 {
    s.map_or(-1, |s| s.len() as i32)
}

/// # Safety
/// `(ptr, len)` is a string the bridge allocated with `tw:realloc`.
pub unsafe fn string(ptr: i32, len: i32) -> String {
    if len == 0 {
        return String::new();
    }
    let len = len as u32 as usize;
    String::from_utf8_unchecked(Vec::from_raw_parts(ptr as u32 as *mut u8, len, len))
}

/// # Safety
/// As [`string`], or absent as `len = u32::MAX`.
pub unsafe fn opt_string(ptr: i32, len: i32) -> Option<String> {
    (len != -1).then(|| string(ptr, len))
}

/// A string the bridge frees with `tw:free`.
pub fn into_str(s: String) -> (i32, i32) {
    let s = s.into_boxed_str();
    let len = s.len();
    if len == 0 {
        return (1, 0);
    }
    (Box::into_raw(s) as *mut u8 as i32, len as i32)
}

pub fn into_opt_str(s: Option<String>) -> (i32, i32) {
    s.map_or((0, -1), into_str)
}

/// A nonzero status of an import with no `throws`.
pub fn check(status: i32, key: &str) {
    if status != 0 {
        panic!("`{key}` threw");
    }
}

/// The error of a status-1 import, read through its `("tw:err", E)`.
///
/// # Safety
/// `read` is the `tw:err` import of the member that returned `status`, and
/// its spilled results have been popped.
pub unsafe fn error(status: i32, read: unsafe extern "C" fn() -> i32, key: &str) -> Error {
    if status != 1 {
        panic!("`{key}` threw a foreign exception");
    }
    let arm = read();
    let message = Ref(ret_i32());
    let status = unbox_str(message.raw());
    let (ptr, len) = (ret_i32(), ret_i32());
    Error {
        arm,
        message: match status {
            0 => string(ptr, len),
            _ => String::new(),
        },
    }
}

#[unsafe(export_name = "tw:realloc")]
pub unsafe extern "C" fn tw_realloc(
    old: *mut u8,
    old_size: usize,
    align: usize,
    new_size: usize,
) -> *mut u8 {
    let ptr = match (old_size, new_size) {
        (0, 0) => return align as *mut u8,
        (0, _) => alloc(Layout::from_size_align_unchecked(new_size, align)),
        (_, 0) => {
            dealloc(old, Layout::from_size_align_unchecked(old_size, align));
            return align as *mut u8;
        }
        _ => realloc(
            old,
            Layout::from_size_align_unchecked(old_size, align),
            new_size,
        ),
    };
    if ptr.is_null() {
        handle_alloc_error(Layout::from_size_align_unchecked(new_size, align));
    }
    ptr
}

#[unsafe(export_name = "tw:free")]
pub unsafe extern "C" fn tw_free(ptr: *mut u8, size: usize, align: usize) {
    if size != 0 {
        dealloc(ptr, Layout::from_size_align_unchecked(size, align));
    }
}
