#[cfg(feature = "quickjs")]
use std::ffi::CString;
use std::{ffi::CStr, io::Read, ptr::NonNull, sync::Arc};

use ink_error::{Result, error};
#[cfg(feature = "quickjs")]
use ink_runtime::Script;
use crate::java::{Env, Global, JObject};
use ndk::asset::AssetManager;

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

    fn open(&self, name: &CStr) -> Option<ndk::asset::Asset> {
        unsafe { AssetManager::from_ptr(self.0.pointer) }.open(name)
    }

    #[cfg(feature = "store")]
    pub(super) fn java_manager(&self) -> JObject<'_> {
        self.0._owner.object()
    }

    pub(super) fn read(&self, name: &CStr) -> Result<Vec<u8>> {
        contents(self.open(name).ok_or_else(|| error!("missing asset {}", name.to_string_lossy()))?)
    }

    /// Load the `<stem>.js` source.
    #[cfg(feature = "quickjs")]
    pub(super) fn script(&self, stem: &str) -> Result<Script> {
        let source = self.read(&CString::new(format!("{stem}.js"))?)?;
        let source = String::from_utf8(source).map_err(|_| error!("JavaScript asset is not UTF-8"))?;
        Ok(Script::Source(source))
    }
}

fn contents(mut asset: ndk::asset::Asset) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(asset.length());
    asset.read_to_end(&mut bytes)?;
    Ok(bytes)
}
