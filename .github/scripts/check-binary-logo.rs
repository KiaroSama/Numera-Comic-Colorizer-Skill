#[path = "../../rust/numera-comic-colorizer-cli/windows_icon.rs"]
mod windows_icon;

use std::io::{self, Read};
use windows_icon::{RESOURCE_ID, RT_GROUP_ICON, RT_ICON, RT_RCDATA, icons, read_u16, read_u32};

const LOGO: &[u8] = include_bytes!("../../assets/Logo.png");
const ICO: &[u8] = include_bytes!("../../assets/Logo.ico");

fn main() -> io::Result<()> {
    let mut binary = Vec::new();
    io::stdin().read_to_end(&mut binary)?;
    if binary.starts_with(b"MZ") {
        check_pe(&binary).ok_or_else(|| io::Error::other("Incorrect Windows logo resources"))?;
    } else if !binary.starts_with(b"\x7fELF")
        || !binary.windows(LOGO.len()).any(|bytes| bytes == LOGO)
    {
        return Err(io::Error::other("Approved PNG missing from ELF binary"));
    }
    println!("Verified embedded logo");
    Ok(())
}

fn check_pe(binary: &[u8]) -> Option<()> {
    let (resources, rva) = pe_resources(binary)?;
    if resource(resources, rva, RT_RCDATA, RESOURCE_ID)? != LOGO {
        return None;
    }

    let group = resource(resources, rva, RT_GROUP_ICON, RESOURCE_ID)?;
    let images = icons(ICO)?;
    let sizes = [16, 24, 32, 48, 64, 128, 0];
    if group.get(..6)? != ICO.get(..6)? || group.len() != 6 + sizes.len() * 14 {
        return None;
    }
    for ((entry, image), size) in group[6..].chunks_exact(14).zip(images).zip(sizes) {
        let id = read_u16(entry, 12)?;
        if entry.get(..2)? != [size, size]
            || entry.get(..12)? != image.metadata
            || resource(resources, rva, RT_ICON, id)? != image.image
        {
            return None;
        }
    }
    Some(())
}

fn pe_resources(binary: &[u8]) -> Option<(&[u8], u32)> {
    let pe = binary.get(read_u32(binary, 0x3c)? as usize..)?;
    if !pe.starts_with(b"PE\0\0") {
        return None;
    }
    let optional_len = usize::from(read_u16(pe, 20)?);
    let optional = pe.get(24..24 + optional_len)?;
    if read_u16(optional, 0)? != 0x20b || read_u32(optional, 108)? < 3 {
        return None;
    }
    let rva = read_u32(optional, 128)?;
    let size = read_u32(optional, 132)? as usize;
    let count = usize::from(read_u16(pe, 6)?);
    let sections = pe.get(24 + optional_len..)?;
    sections.chunks_exact(40).take(count).find_map(|section| {
        let offset = rva.checked_sub(read_u32(section, 12)?)? as usize;
        let raw_size = read_u32(section, 16)? as usize;
        let raw_offset = read_u32(section, 20)? as usize;
        let data = binary.get(raw_offset..)?.get(..raw_size)?.get(offset..)?;
        Some((data.get(..size)?, rva))
    })
}

fn resource(table: &[u8], rva: u32, kind: u16, id: u16) -> Option<&[u8]> {
    const DIRECTORY: u32 = 1 << 31;
    let types = find_entry(table, 0, kind)?;
    let names = find_entry(table, (types ^ DIRECTORY) as usize, id)?;
    if types & DIRECTORY == 0 || names & DIRECTORY == 0 {
        return None;
    }
    let data = find_entry(table, (names ^ DIRECTORY) as usize, 0)?;
    if data & DIRECTORY != 0 {
        return None;
    }
    let leaf = table.get(data as usize..)?;
    let offset = read_u32(leaf, 0)?.checked_sub(rva)? as usize;
    let len = read_u32(leaf, 4)? as usize;
    table.get(offset..)?.get(..len)
}

fn find_entry(table: &[u8], offset: usize, id: u16) -> Option<u32> {
    let directory = table.get(offset..)?;
    let count = usize::from(read_u16(directory, 12)?) + usize::from(read_u16(directory, 14)?);
    directory
        .get(16..16 + count * 8)?
        .chunks_exact(8)
        .find(|entry| read_u32(entry, 0) == Some(u32::from(id)))
        .and_then(|entry| read_u32(entry, 4))
}
