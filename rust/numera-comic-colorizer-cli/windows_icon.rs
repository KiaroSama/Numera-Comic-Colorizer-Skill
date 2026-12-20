pub const RT_ICON: u16 = 3;
pub const RT_RCDATA: u16 = 10;
pub const RT_GROUP_ICON: u16 = 14;
pub const RESOURCE_ID: u16 = 1;

pub struct Icon<'a> {
    pub metadata: &'a [u8],
    pub image: &'a [u8],
}

pub fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..)?.first_chunk().copied()?,
    ))
}

pub fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..)?.first_chunk().copied()?,
    ))
}

pub fn icons(ico: &[u8]) -> Option<Vec<Icon<'_>>> {
    if !ico.starts_with(&[0, 0, 1, 0]) {
        return None;
    }
    let count = usize::from(read_u16(ico, 4)?);
    if count == 0 {
        return None;
    }
    ico.get(6..6 + count * 16)?
        .as_chunks::<16>()
        .0
        .iter()
        .map(|entry| {
            let size = read_u32(entry, 8)? as usize;
            let offset = read_u32(entry, 12)? as usize;
            Some(Icon {
                metadata: &entry[..12],
                image: ico.get(offset..offset.checked_add(size)?)?,
            })
        })
        .collect()
}
