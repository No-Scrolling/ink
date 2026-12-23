#[cfg(feature = "quickjs")]
use std::ffi::CString;
use std::{ffi::CStr, ptr::NonNull, sync::Arc};

use ink_error::{Result, ensure, error};
#[cfg(feature = "quickjs")]
use ink_runtime::Script;
use crate::java::{Env, Global, JObject};

struct Manager {
    pointer: NonNull<ndk_sys::AAssetManager>,
    // The native manager is valid while its Java owner is reachable.
    _owner: Global,
}

// AAssetManager is documented as safe for concurrent use; the global reference keeps it alive.
unsafe impl Send for Manager {}
unsafe impl Sync for Manager {}

/// The APK's assets, readable from any thread.
#[derive(Clone)]
pub(super) struct BundleAssets(Arc<Manager>);

impl BundleAssets {
    pub(super) fn new(env: Env<'_>, manager: JObject<'_>) -> Option<Self> {
        let owner = env.global(manager)?;
        let pointer = unsafe { ndk_sys::AAssetManager_fromJava(env.as_raw().cast(), manager.as_raw().cast()) };
        let pointer = NonNull::new(pointer)?;
        Some(Self(Arc::new(Manager { pointer, _owner: owner })))
    }

    #[cfg(feature = "store")]
    pub(super) fn java_manager(&self) -> JObject<'_> {
        self.0._owner.object()
    }

    pub(super) fn read(&self, name: &CStr) -> Result<Vec<u8>> {
        let mode = ndk_sys::AASSET_MODE_BUFFER as i32;
        let asset = unsafe { ndk_sys::AAssetManager_open(self.0.pointer.as_ptr(), name.as_ptr(), mode) };
        ensure!(!asset.is_null(), "missing asset {}", name.to_string_lossy());
        let bytes = unsafe { ndk_sys::AAsset_getBuffer(asset) };
        let contents = (!bytes.is_null()).then(|| {
            // SAFETY: the buffer holds the whole asset until the asset closes.
            unsafe { std::slice::from_raw_parts(bytes.cast::<u8>(), ndk_sys::AAsset_getLength(asset) as usize) }.to_vec()
        });
        unsafe { ndk_sys::AAsset_close(asset) };
        contents.ok_or_else(|| error!("cannot read asset {}", name.to_string_lossy()))
    }

    /// Load the `<stem>.js` source.
    #[cfg(feature = "quickjs")]
    pub(super) fn script(&self, stem: &str) -> Result<Script> {
        let source = self.read(&CString::new(format!("{stem}.js"))?)?;
        let source = String::from_utf8(source).map_err(|_| error!("JavaScript asset is not UTF-8"))?;
        Ok(Script::Source(source))
    }
}
