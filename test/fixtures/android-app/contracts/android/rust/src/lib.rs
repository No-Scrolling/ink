use std::{ffi::c_void, hint::black_box};

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_RustPackagingProbe_value(
    _env: *mut c_void,
    _class: *mut c_void,
) -> i32 {
    31_415
}

#[inline(never)]
fn fixture_panic(value: Option<i32>) -> i32 {
    value.expect("a fixture value")
}

#[inline(never)]
fn fixture_segfault(at: *mut i32) {
    unsafe { at.write_volatile(1) };
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_RustPackagingProbe_crash(
    _env: *mut c_void,
    _class: *mut c_void,
    panics: u8,
) -> i32 {
    if panics == 0 {
        fixture_segfault(black_box(std::ptr::null_mut()));
    }
    fixture_panic(black_box(None))
}
