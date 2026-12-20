mod windows_icon;

use std::{env, fs, io, path::PathBuf};
use windows_icon::{RESOURCE_ID, RT_GROUP_ICON, RT_ICON, RT_RCDATA, icons};

const LOGO: &str = "../../assets/Logo.png";
const ICON: &str = "../../assets/Logo.ico";

fn main() -> io::Result<()> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=windows_icon.rs");
    println!("cargo::rerun-if-changed={LOGO}");
    println!("cargo::rerun-if-changed={ICON}");
    if !matches!(env::var("CARGO_CFG_TARGET_ENV").as_deref(), Ok("msvc")) {
        return Ok(());
    }

    let logo = fs::read(LOGO)?;
    let icon = fs::read(ICON)?;
    let images = icons(&icon)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid assets/Logo.ico"))?;
    let mut resource = Vec::new();
    let mut group = icon[..6].to_vec();
    // The linker expects a null entry before the architecture-independent resources.
    add_resource(&mut resource, 0, 0, &[])?;
    for (image, id) in images.iter().zip(1..=u16::MAX) {
        add_resource(&mut resource, RT_ICON, id, image.image)?;
        group.extend_from_slice(image.metadata);
        group.extend_from_slice(&id.to_le_bytes());
    }
    add_resource(&mut resource, RT_GROUP_ICON, RESOURCE_ID, &group)?;
    add_resource(&mut resource, RT_RCDATA, RESOURCE_ID, &logo)?;

    let out =
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("Cargo did not set OUT_DIR"))?;
    let path = PathBuf::from(out).join("logo.res");
    fs::write(&path, resource)?;
    println!(
        "cargo::rustc-link-arg-bin=numera-comic-colorizer={}",
        path.display()
    );
    Ok(())
}

fn add_resource(output: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) -> io::Result<()> {
    let len = u32::try_from(data.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Windows resource too large"))?;
    output.extend_from_slice(&len.to_le_bytes());
    output.extend_from_slice(&32u32.to_le_bytes());
    for word in [u16::MAX, kind, u16::MAX, id] {
        output.extend_from_slice(&word.to_le_bytes());
    }
    output.extend_from_slice(&[0; 16]);
    output.extend_from_slice(data);
    output.resize(output.len().next_multiple_of(4), 0);
    Ok(())
}
