use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result};
use image::ImageFormat;

use crate::{Project, javascript::Asset, write_if_changed};

/// What a release stores for one of the app's files.
///
/// A PNG becomes a lossless WebP if that is smaller. It keeps its name, which the app's code has, as
/// Android goes by what is in an image. Each PNG is converted once: the work directory keeps its
/// WebP, or an empty file if it has to stay a PNG.
pub(crate) fn stored(project: &Project, assets: &[Asset]) -> Result<Vec<PathBuf>> {
    let directory = project.work_path().join("images");
    let waiting: Vec<_> = assets
        .iter()
        .filter(|asset| asset.name.ends_with(".png") && !directory.join(&asset.name).is_file())
        .collect();
    if !waiting.is_empty() {
        fs::create_dir_all(&directory)?;
        convert(project, &directory, &waiting)?;
    }
    assets
        .iter()
        .map(|asset| {
            let webp = directory.join(&asset.name);
            let smaller = asset.name.ends_with(".png") && webp.metadata()?.len() > 0;
            Ok(if smaller { webp } else { asset.path.clone() })
        })
        .collect()
}

fn convert(project: &Project, directory: &Path, assets: &[&Asset]) -> Result<()> {
    let script = project.work_path().join("images.js");
    write_if_changed(&script, include_bytes!("images.js"))?;
    let new = |asset: &Asset| directory.join(format!("{}.new", asset.name));
    let mut command = Command::new("bun");
    command.arg("--no-env-file").arg(script);
    for asset in assets {
        let png = fs::read(&asset.path).with_context(|| format!("could not read {}", asset.path.display()))?;
        if is_plain(&png) {
            command.arg(&asset.path).arg(new(asset));
        }
    }
    command.output().context("could not run Bun")?;
    for asset in assets {
        let path = new(asset);
        if !path.is_file() || !is_better(&fs::read(&asset.path)?, &fs::read(&path)?) {
            fs::write(&path, [])?;
        }
        fs::rename(&path, directory.join(&asset.name))?;
    }
    Ok(())
}

/// Whether a PNG has nothing that a WebP would lose or that Android would read in another way: 16 bits
/// a channel, frames, a rotation, or colours other than sRGB.
fn is_plain(png: &[u8]) -> bool {
    if png.get(24).is_none_or(|bits| *bits > 8) {
        return false;
    }
    let mut kinds = Vec::new();
    let mut rest = &png[8..];
    while let Some((header, body)) = rest.split_first_chunk::<8>() {
        let [a, b, c, d, kind @ ..] = *header;
        kinds.push(kind);
        rest = body.get(u32::from_be_bytes([a, b, c, d]) as usize + 4..).unwrap_or_default();
    }
    let has = |kind: &[u8; 4]| kinds.contains(kind);
    let other_colours = has(b"iCCP") || has(b"cICP") || (has(b"gAMA") || has(b"cHRM")) && !has(b"sRGB");
    !other_colours && !has(b"acTL") && !has(b"eXIf")
}

fn is_better(png: &[u8], webp: &[u8]) -> bool {
    let decode = |bytes, format| image::load_from_memory_with_format(bytes, format).map(|image| image.into_rgba8());
    let (Ok(before), Ok(after)) = (decode(png, ImageFormat::Png), decode(webp, ImageFormat::WebP)) else {
        return false;
    };
    // A pixel that is fully transparent has no colour on the screen, and the encoder drops it.
    webp.len() < png.len()
        && before.dimensions() == after.dimensions()
        && before.pixels().zip(after.pixels()).all(|(before, after)| before == after || before[3] == 0 && after[3] == 0)
}
