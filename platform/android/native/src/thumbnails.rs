// Only the network adapter grants a cache directory, after resolving HTTP freshness or an offline pin.
// Fixed slots bound storage without scanning a directory or updating an index while scrolling.
use crate::rgba::zeroed_pixels;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        mpsc::{SyncSender, sync_channel},
    },
};

const SLOTS: u8 = 128;
const MAX_SIDE: u32 = 192;
const MAX_SOURCE: usize = 512 * 1024;

pub(crate) struct Thumbnail {
    path: PathBuf,
    key: [u8; 32],
    size: usize,
}

impl Thumbnail {
    pub(crate) fn new(directory: &str, width: u32, height: u32, source: &[u8]) -> Option<Self> {
        if directory.is_empty()
            || width == 0
            || height == 0
            || width.max(height) > MAX_SIDE
            || source.len() > MAX_SOURCE
        {
            return None;
        }
        let key: [u8; 32] = Sha256::new()
            .chain_update(width.to_le_bytes())
            .chain_update(height.to_le_bytes())
            .chain_update(source)
            .finalize()
            .into();
        let path = Path::new(directory).join((key[0] % SLOTS).to_string());
        Some(Self {
            path,
            key,
            size: (width * height * 4) as usize,
        })
    }

    pub(crate) fn from_file(directory: &str, width: u32, height: u32, file: &File) -> Option<Self> {
        use std::os::unix::fs::FileExt;
        if width.max(height) > MAX_SIDE {
            return None;
        }
        let len = file.metadata().ok()?.len();
        if len > MAX_SOURCE as u64 {
            return None;
        }
        let mut bytes = vec![0; len as usize];
        file.read_exact_at(&mut bytes, 0).ok()?;
        Self::new(directory, width, height, &bytes)
    }

    pub(crate) fn read(&self) -> Option<Arc<[u8]>> {
        let mut file = File::open(&self.path).ok()?;
        let mut key = [0; 32];
        file.read_exact(&mut key).ok()?;
        if key != self.key {
            return None;
        }
        let mut pixels = zeroed_pixels(self.size);
        file.read_exact(Arc::get_mut(&mut pixels)?).ok()?;
        let mut checksum = [0; 32];
        file.read_exact(&mut checksum).ok()?;
        (Sha256::digest(&pixels)[..] == checksum).then_some(pixels)
    }

    // Never hold back a visible image for a disk write. Drop work during large bursts.
    pub(crate) fn enqueue(self, pixels: Arc<[u8]>) {
        static WRITER: OnceLock<SyncSender<(Thumbnail, Arc<[u8]>)>> = OnceLock::new();
        let writer = WRITER.get_or_init(|| {
            let (tx, rx) = sync_channel::<(Thumbnail, Arc<[u8]>)>(8);
            let _ = std::thread::Builder::new()
                .name("ink-thumbnails".into())
                .spawn(move || {
                    for (entry, pixels) in rx {
                        let _ = entry.save(&pixels);
                    }
                });
            tx
        });
        let _ = writer.try_send((self, pixels));
    }

    fn save(&self, pixels: &[u8]) -> std::io::Result<()> {
        // The adapter removes the directory on account reset. Never recreate it from a late decode.
        let temp = self.path.with_extension("tmp");
        let mut file = File::create(&temp)?;
        file.write_all(&self.key)?;
        file.write_all(pixels)?;
        file.write_all(&Sha256::digest(pixels))?;
        fs::rename(temp, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoded_pixels_follow_the_source_and_size_and_cannot_survive_clear() {
        let dir = std::env::temp_dir().join(format!("ink-thumbnails-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let root = dir.to_str().unwrap();
        let entry = Thumbnail::new(root, 2, 1, b"first").unwrap();
        let pixels = [12, 34, 56, 255, 0, 255, 0, 128];
        Thumbnail::new(root, 2, 1, b"first")
            .unwrap()
            .enqueue(Arc::from(pixels));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !entry.path.exists() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        let source = dir.join("cover.png");
        fs::write(&source, b"first").unwrap();
        let reopened = Thumbnail::from_file(root, 2, 1, &File::open(source).unwrap()).unwrap();
        assert_eq!(reopened.read().unwrap().as_ref(), pixels);
        for other in [
            Thumbnail::new(root, 1, 2, b"first"),
            Thumbnail::new(root, 2, 1, b"changed"),
        ] {
            let mut other = other.unwrap();
            other.path = entry.path.clone(); // Force a slot collision.
            assert!(other.read().is_none());
        }
        let mut bytes = fs::read(&entry.path).unwrap();
        // Existing cache slots contain the key, packed RGBA, then the pixel checksum.
        assert_eq!(bytes.len(), 32 + pixels.len() + 32);
        assert_eq!(&bytes[32..40], &pixels);
        fs::write(&entry.path, &bytes[..39]).unwrap();
        assert!(reopened.read().is_none());
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&entry.path, bytes).unwrap();
        assert!(reopened.read().is_none());
        fs::remove_dir_all(&dir).unwrap();
        assert!(entry.save(&pixels).is_err());
        assert!(!dir.exists());
    }
}
