//! Apps compiled to machine code. These declarations mirror `program/ink_program.h`.
use std::{ffi::c_void, sync::atomic::AtomicBool};

pub const ABI: u32 = 3;

pub(crate) const FAILED: i32 = -1;
pub(crate) const PENDING: i32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bytes {
    pub data: *const u8,
    pub length: usize,
}

#[repr(C)]
pub struct Host {
    pub context: *mut c_void,
    pub stopped: *const AtomicBool,
    pub error: unsafe extern "C" fn(*mut c_void) -> Bytes,
    pub fail: unsafe extern "C" fn(*mut c_void, Bytes),
    pub path: unsafe extern "C" fn(*mut c_void, *const f32, usize) -> i32,
    pub commit: unsafe extern "C" fn(*mut c_void, Bytes) -> i32,
    pub post: unsafe extern "C" fn(*mut c_void, Bytes) -> i32,
    pub post_bytes: unsafe extern "C" fn(*mut c_void, Bytes, Bytes) -> i32,
    pub next_id: unsafe extern "C" fn(*mut c_void, *mut f64) -> i32,
    pub schedule: unsafe extern "C" fn(*mut c_void, u32, u32),
    pub cancel: unsafe extern "C" fn(*mut c_void, u32),
    pub now: unsafe extern "C" fn(*mut c_void) -> f64,
    pub url: unsafe extern "C" fn(*mut c_void, u32, Bytes, *const Bytes) -> Bytes,
}

/// An app compiled to machine code. Its symbol is `ink_program_<name>`.
#[repr(C)]
pub struct Program {
    pub(crate) abi: u32,
    pub(crate) start: unsafe extern "C" fn(*const Host) -> i32,
    pub(crate) receive: unsafe extern "C" fn(Bytes, *const Bytes) -> i32,
    pub(crate) resolve: unsafe extern "C" fn(f64, *const Bytes, *const Bytes, *const Bytes, i32) -> i32,
    pub(crate) fire_timer: unsafe extern "C" fn(u32) -> i32,
    pub(crate) run_jobs: unsafe extern "C" fn(u32) -> i32,
    pub(crate) idle: unsafe extern "C" fn() -> i64,
    pub(crate) collect: unsafe extern "C" fn(),
    pub(crate) stop: unsafe extern "C" fn(),
}

#[cfg(unix)]
impl Program {
    /// Load the program named `app` from a shared library, for host tools and tests. The library
    /// stays loaded, and opening the same file again returns the same program.
    pub fn open(path: impl AsRef<std::path::Path>) -> anyhow::Result<&'static Program> {
        Self::open_named(path, "app")
    }

    /// `open` for a library that holds programs compiled under other names.
    pub fn open_named(path: impl AsRef<std::path::Path>, name: &str) -> anyhow::Result<&'static Program> {
        use std::{
            ffi::{CStr, CString, c_char, c_int},
            os::unix::ffi::OsStringExt,
        };
        unsafe extern "C" {
            fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
            fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
            fn dlerror() -> *const c_char;
        }
        const RTLD_NOW: c_int = 2;
        let path = path.as_ref();
        // A bare file name would search the system's library paths instead.
        let library = CString::new(std::path::absolute(path)?.into_os_string().into_vec())?;
        let failure = || {
            let error = unsafe { dlerror() };
            let reason = if error.is_null() {
                "unknown error".into()
            } else {
                unsafe { CStr::from_ptr(error) }.to_string_lossy()
            };
            anyhow::anyhow!("could not load {}: {reason}", path.display())
        };
        let handle = unsafe { dlopen(library.as_ptr(), RTLD_NOW) };
        if handle.is_null() {
            return Err(failure());
        }
        let name = CString::new(format!("ink_program_{name}"))?;
        let symbol = unsafe { dlsym(handle, name.as_ptr()) };
        unsafe { symbol.cast::<Program>().as_ref() }.ok_or_else(failure)
    }
}
