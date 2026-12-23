use ink_error::{Result, ensure};

use crate::IconShape;

const MAGIC: &[u8] = b"INKICON\x02";
const MAX_BYTES: usize = 16 * 1024 * 1024;

pub struct ReactIcon {
    pub name: String,
    pub filled: bool,
    pub shape: IconShape,
}

impl ReactIcon {
    pub fn encode(icons: &[Self]) -> Result<Vec<u8>> {
        let mut bytes = MAGIC.to_vec();
        for icon in icons {
            ensure!(
                icon.name.len() <= u16::MAX as usize,
                "icon name is too long"
            );
            bytes.extend_from_slice(&(icon.name.len() as u16).to_le_bytes());
            bytes.extend_from_slice(icon.name.as_bytes());
            bytes.push(u8::from(icon.filled));
            let shape = icon.shape.as_bytes();
            bytes.extend_from_slice(&u32::try_from(shape.len())?.to_le_bytes());
            bytes.extend_from_slice(shape);
            ensure!(bytes.len() <= MAX_BYTES, "icon assets are too large");
        }
        Ok(bytes)
    }

    pub fn decode(mut bytes: &[u8]) -> Result<Vec<Self>> {
        ensure!(bytes.len() <= MAX_BYTES, "icon assets are too large");
        ensure!(
            take(&mut bytes, MAGIC.len())? == MAGIC,
            "unsupported icon asset format; rebuild the app"
        );
        let mut icons = Vec::new();
        while !bytes.is_empty() {
            let name_len = u16::from_le_bytes(take(&mut bytes, 2)?.try_into()?) as usize;
            let name = std::str::from_utf8(take(&mut bytes, name_len)?)?.to_owned();
            let filled = take(&mut bytes, 1)?[0];
            ensure!(filled <= 1, "invalid icon variant");
            let shape_len = u32::from_le_bytes(take(&mut bytes, 4)?.try_into()?) as usize;
            icons.push(Self {
                name,
                filled: filled == 1,
                shape: IconShape::from_bytes(take(&mut bytes, shape_len)?),
            });
        }
        Ok(icons)
    }
}

fn take<'a>(bytes: &mut &'a [u8], count: usize) -> Result<&'a [u8]> {
    let (value, rest) = bytes
        .split_at_checked(count)
        .ok_or_else(|| ink_error::error!("truncated icon assets"))?;
    *bytes = rest;
    Ok(value)
}
