//! Apps compiled to machine code. These declarations mirror `program/ink_program.h`.
use std::{ffi::c_void, sync::atomic::AtomicBool};

pub const ABI: u32 = 8;

pub(crate) const FAILED: i32 = -1;
pub(crate) const PENDING: i32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bytes {
    pub data: *const u8,
    pub length: usize,
}

/// Text as a program holds it: UTF-16 units if `wide`, and otherwise Latin-1.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Text {
    pub units: *const c_void,
    pub length: usize,
    pub wide: bool,
}

#[repr(C)]
pub struct Host {
    pub context: *mut c_void,
    pub stopped: *const AtomicBool,
    pub calls: *const HostCalls,
}

#[repr(C)]
pub struct HostCalls {
    pub error: unsafe extern "C" fn(*mut c_void) -> Bytes,
    pub fail: unsafe extern "C" fn(*mut c_void, Bytes),
    pub commit: unsafe extern "C" fn(*mut c_void, Bytes) -> i32,
    pub post: unsafe extern "C" fn(*mut c_void, Bytes) -> i32,
    pub post_bytes: unsafe extern "C" fn(*mut c_void, Bytes, Bytes) -> i32,
    pub next_id: unsafe extern "C" fn(*mut c_void, *mut f64) -> i32,
    pub schedule: unsafe extern "C" fn(*mut c_void, u32, u32),
    pub cancel: unsafe extern "C" fn(*mut c_void, u32),
    pub now: unsafe extern "C" fn(*mut c_void) -> f64,
    pub url: unsafe extern "C" fn(*mut c_void, u32, Bytes, *const Bytes) -> Bytes,
    pub intl: unsafe extern "C" fn(*mut c_void, u32, Bytes, *const Bytes) -> Bytes,
    pub locale: unsafe extern "C" fn(*mut c_void, u32, Bytes) -> Bytes,
    pub orders: unsafe extern "C" fn(*mut c_void, Bytes) -> Bytes,
    pub collator: unsafe extern "C" fn(*mut c_void, Bytes) -> u32,
    pub compare: unsafe extern "C" fn(*mut c_void, u32, *const Text, *const Text) -> i32,
}

/// One run of a program, with a heap and variables of its own.
#[repr(C)]
pub(crate) struct Instance {
    _private: [u8; 0],
}

/// The bundles a program may hold. A runtime evaluates one of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    App,
    Worker,
    Overlay,
}

/// An app compiled to machine code. Its symbol is `ink_program_<name>`. Any number of runtimes can
/// run one program at once.
#[repr(C)]
pub struct Program {
    pub(crate) abi: u32,
    pub(crate) entries: u32,
    pub(crate) create: unsafe extern "C" fn(*const Host, u32) -> *mut Instance,
    pub(crate) start: unsafe extern "C" fn(*mut Instance) -> i32,
    pub(crate) receive: unsafe extern "C" fn(*mut Instance, Bytes, *const Bytes) -> i32,
    pub(crate) resolve:
        unsafe extern "C" fn(*mut Instance, f64, *const Bytes, *const Bytes, *const Bytes, i32) -> i32,
    pub(crate) fire_timer: unsafe extern "C" fn(*mut Instance, u32) -> i32,
    pub(crate) run_jobs: unsafe extern "C" fn(*mut Instance, u32) -> i32,
    pub(crate) idle: unsafe extern "C" fn(*mut Instance) -> i64,
    pub(crate) collect: unsafe extern "C" fn(*mut Instance),
    pub(crate) interrupt: unsafe extern "C" fn(*mut Instance),
    pub(crate) stop: unsafe extern "C" fn(*mut Instance),
}

impl Program {
    /// Whether the program holds this bundle.
    pub fn has(&self, entry: Entry) -> bool {
        self.abi == ABI && self.entries & (1 << entry as u32) != 0
    }
}

#[cfg(unix)]
impl Program {
    /// Load the program named `app` from a shared library, for host tools and tests. The library
    /// stays loaded, and opening the same file again returns the same program.
    pub fn open(path: impl AsRef<std::path::Path>) -> ink_error::Result<&'static Program> {
        Self::open_named(path, "app")
    }

    /// `open` for a library that holds programs compiled under other names.
    pub fn open_named(path: impl AsRef<std::path::Path>, name: &str) -> ink_error::Result<&'static Program> {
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
            ink_error::error!("could not load {}: {reason}", path.display())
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
