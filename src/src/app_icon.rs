//! The tray and the Explorer executable share the same desktop glyph.

fn sample(u: i32, v: i32) -> u32 {
    let dx = u - u.clamp(32, 96);
    let dy = v - v.clamp(32, 96);
    match (u / 8, v / 8) {
        (4..=11, 5..=8) => 0xff10316c,
        (2..=13, 3..=10) | (7..=8, 11) | (5..=10, 12) => 0xffffffff,
        _ if dx * dx + dy * dy <= 32 * 32 => 0xff2162da,
        _ => 0,
    }
}

/// Pixel-aligned at 16 px. Return premultiplied BGRA for the Win32 DIB.
pub fn pixel(x: i32, y: i32, size: i32) -> u32 {
    let mut channels = [0u32; 4];
    for dy in 0..4 {
        for dx in 0..4 {
            let u = (x * 8 + dx * 2 + 1) * 128 / (size * 8);
            let v = (y * 8 + dy * 2 + 1) * 128 / (size * 8);
            for (sum, c) in channels.iter_mut().zip(sample(u, v).to_le_bytes()) {
                *sum += c as u32;
            }
        }
    }
    u32::from_le_bytes(channels.map(|c| ((c + 8) / 16) as u8))
}
