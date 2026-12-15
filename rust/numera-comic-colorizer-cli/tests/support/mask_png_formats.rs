//! Ordinary PNG fixtures with unchanged decoded samples and different container formats.

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    let mut crc = !0u32;
    for &byte in kind.iter().chain(payload) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}

pub fn subbyte_gray(original: &[u8], depth: u8) -> Vec<u8> {
    assert!(matches!(depth, 1 | 2 | 4));
    let image = image::load_from_memory(original).unwrap().into_luma8();
    let row_size = (image.width() as usize * usize::from(depth)).div_ceil(8);
    let mut samples = Vec::new();
    for row in image.as_raw().chunks(image.width() as usize) {
        samples.push(0); // No filter; each scanline starts at a byte boundary.
        let mut packed = vec![0; row_size];
        for (x, &value) in row.iter().enumerate() {
            assert!(matches!(value, 0 | 255));
            let bit = x * usize::from(depth);
            let sample = if value == 0 { 0 } else { (1u8 << depth) - 1 };
            packed[bit / 8] |= sample << (8 - usize::from(depth) - bit % 8);
        }
        samples.extend(packed);
    }
    // One stored DEFLATE block suffices for the small synthetic page.
    let len = u16::try_from(samples.len()).unwrap();
    let mut compressed = vec![0x78, 0x01, 0x01];
    compressed.extend_from_slice(&len.to_le_bytes());
    compressed.extend_from_slice(&(!len).to_le_bytes());
    compressed.extend_from_slice(&samples);
    let (mut a, mut b) = (1u32, 0u32);
    for sample in samples {
        a = (a + u32::from(sample)) % 65_521;
        b = (b + a) % 65_521;
    }
    compressed.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut header = Vec::new();
    header.extend_from_slice(&image.width().to_be_bytes());
    header.extend_from_slice(&image.height().to_be_bytes());
    header.extend_from_slice(&[depth, 0, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &compressed);
    chunk(&mut out, b"IEND", &[]);
    out
}

pub fn animated(original: &[u8]) -> Vec<u8> {
    // Two equal full-size frames keep the ordinary decoder's samples unchanged.
    let frame = |sequence: u32| {
        let mut control = sequence.to_be_bytes().to_vec();
        control.extend_from_slice(&original[16..24]);
        control.extend_from_slice(&[0; 8]); // Frame offsets.
        control.extend_from_slice(&[0, 1, 0, 10, 0, 0]); // Delay, dispose, blend.
        control
    };
    let mut out = original[..8].to_vec();
    let mut rest = &original[8..];
    let mut data = Vec::new();
    while !rest.is_empty() {
        let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        let kind = &rest[4..8];
        let payload = &rest[8..8 + len];
        if kind == b"IEND" {
            chunk(&mut out, b"fcTL", &frame(1));
            let mut frame_data = 2u32.to_be_bytes().to_vec();
            frame_data.extend_from_slice(&data);
            chunk(&mut out, b"fdAT", &frame_data);
        }
        out.extend_from_slice(&rest[..len + 12]);
        if kind == b"IHDR" {
            chunk(&mut out, b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]);
            chunk(&mut out, b"fcTL", &frame(0));
        } else if kind == b"IDAT" {
            data.extend_from_slice(payload);
        }
        rest = &rest[len + 12..];
    }
    out
}
