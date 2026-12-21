//! Apps compiled to machine code. These declarations mirror `program/ink_program.h`.
use std::ffi::c_void;

pub const ABI: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bytes {
    pub data: *const u8,
    pub length: usize,
}

#[repr(C)]
pub struct Host {
    pub context: *mut c_void,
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
    pub domain_to_ascii: unsafe extern "C" fn(*mut c_void, Bytes) -> Bytes,
}

/// An app compiled to machine code. Its symbol is `ink_program_<name>`.
#[repr(C)]
pub struct Program {
    abi: u32,
    start: unsafe extern "C" fn(*const Host) -> i32,
    receive: unsafe extern "C" fn(Bytes, *const Bytes) -> i32,
    resolve: unsafe extern "C" fn(f64, *const Bytes, *const Bytes, *const Bytes, i32) -> i32,
    fire_timer: unsafe extern "C" fn(u32) -> i32,
    run_jobs: unsafe extern "C" fn(u32) -> i32,
    idle: unsafe extern "C" fn() -> i64,
    collect: unsafe extern "C" fn(),
    stop: unsafe extern "C" fn(),
}
