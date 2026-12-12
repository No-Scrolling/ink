use std::{ffi::CStr, io::Read, ptr::NonNull, sync::Arc};

use anyhow::{Context, Result};
#[cfg(feature = "javascript")]
use ink_runtime::{CollectionAsset, Script};
#[cfg(feature = "javascript")]
use std::{ffi::CString, path::{Path, PathBuf}};
use jni::{Env, objects::JObject, refs::Global};
use ndk::asset::AssetManager;

struct Manager {
    pointer: NonNull<ndk_sys::AAssetManager>,
    // The native manager is valid while its Java owner is reachable.
    _owner: Global<JObject<'static>>,
}

// AAssetManager is documented as safe for concurrent use; the global reference keeps it alive.
unsafe impl Send for Manager {}
unsafe impl Sync for Manager {}

/// The APK's assets, readable from any thread.
#[derive(Clone)]
pub(super) struct BundleAssets(Arc<Manager>);

#[cfg(feature = "javascript")]
pub(super) fn development_file(directory: Option<&Path>, name: &str) -> Option<PathBuf> {
    let directory = directory?;
    let generation = std::fs::read_to_string(directory.join("active-worker")).ok()?;
    if generation.is_empty() || !generation.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let path = directory.join(generation).join(name);
    path.is_file().then_some(path)
}

impl BundleAssets {
    pub(super) fn new(env: &mut Env<'_>, manager: &JObject<'_>) -> jni::errors::Result<Self> {
        let owner = env.new_global_ref(manager)?;
        let pointer = unsafe { ndk_sys::AAssetManager_fromJava(env.get_raw().cast(), manager.as_raw().cast()) };
        let pointer = NonNull::new(pointer).ok_or(jni::errors::Error::NullPtr("AssetManager"))?;
        Ok(Self(Arc::new(Manager { pointer, _owner: owner })))
    }

    fn open(&self, name: &CStr) -> Option<ndk::asset::Asset> {
        unsafe { AssetManager::from_ptr(self.0.pointer) }.open(name)
    }

    #[cfg(feature = "javascript")]
    pub(super) fn collection_loader(&self, development: Option<PathBuf>) -> ink_runtime::AssetLoader {
        let assets = self.clone();
        Arc::new(move |name| {
            if let Some(path) = development_file(development.as_deref(), name) {
                return CollectionAsset::open(&path);
            }
            let asset = assets.open(&CString::new(name)?).with_context(|| format!("missing asset {name}"))?;
            if name.ends_with(".inkcol") {
                let region = asset.open_file_descriptor().context("Expected an uncompressed catalogue")?;
                // The APK stays immutable even if Android replaces the installed package.
                unsafe { CollectionAsset::map(&region.fd.into(), region.offset as u64, region.size) }
            } else {
                Ok(CollectionAsset::Stream(Box::new(asset)))
            }
        })
    }

    #[cfg(feature = "store")]
    pub(super) fn java_manager(&self) -> &JObject<'static> {
        self.0._owner.as_ref()
    }

    pub(super) fn read(&self, name: &CStr) -> Result<Vec<u8>> {
        contents(self.open(name).with_context(|| format!("missing asset {}", name.to_string_lossy()))?)
    }

    #[cfg(feature = "javascript")]
    /// Load `<stem>.jsbc` bytecode, falling back to `<stem>.js` source.
    pub(super) fn script(&self, stem: &str) -> Result<Script> {
        if let Some(asset) = self.open(&CString::new(format!("{stem}.jsbc"))?) {
            return Ok(Script::Bytecode(contents(asset)?));
        }
        let source = self.read(&CString::new(format!("{stem}.js"))?)?;
        Ok(Script::Source(String::from_utf8(source).context("JavaScript asset is not UTF-8")?))
    }
}

fn contents(mut asset: ndk::asset::Asset) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(asset.length());
    asset.read_to_end(&mut bytes)?;
    Ok(bytes)
}
