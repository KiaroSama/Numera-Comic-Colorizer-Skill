fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

pub fn build_rar4(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0x52, 0x61, 0x72, 0x21, 0x1A, 0x07, 0x00]);
    let main = [0x73, 0, 0, 13, 0, 0, 0, 0, 0, 0, 0];
    out.extend_from_slice(&((crc32(&main) & 0xFFFF) as u16).to_le_bytes());
    out.extend_from_slice(&main);
    for (name, data) in files {
        let name_bytes = name.as_bytes();
        let head_size = (32 + name_bytes.len()) as u16;
        let mut head = Vec::with_capacity(usize::from(head_size) - 2);
        head.push(0x74);
        head.extend_from_slice(&0x8000u16.to_le_bytes());
        head.extend_from_slice(&head_size.to_le_bytes());
        head.extend_from_slice(&(data.len() as u32).to_le_bytes());
        head.extend_from_slice(&(data.len() as u32).to_le_bytes());
        head.push(3);
        head.extend_from_slice(&crc32(data).to_le_bytes());
        head.extend_from_slice(&0u32.to_le_bytes());
        head.push(20);
        head.push(0x30);
        head.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        head.extend_from_slice(&0u32.to_le_bytes());
        head.extend_from_slice(name_bytes);
        out.extend_from_slice(&((crc32(&head) & 0xFFFF) as u16).to_le_bytes());
        out.extend_from_slice(&head);
        out.extend_from_slice(data);
    }
    let end = [0x7B, 0x00, 0x40, 0x07, 0x00];
    out.extend_from_slice(&((crc32(&end) & 0xFFFF) as u16).to_le_bytes());
    out.extend_from_slice(&end);
    out
}
