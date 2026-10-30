use super::*;
fn bmp(width: u32, height: u32) -> Vec<u8> {
    let stride = (width * 3 + 3) & !3;
    let mut data = vec![0u8; (54 + stride * height) as usize];
    data[0..2].copy_from_slice(b"BM");
    let length = data.len() as u32;
    data[2..6].copy_from_slice(&length.to_le_bytes());
    data[10..14].copy_from_slice(&54u32.to_le_bytes());
    data[14..18].copy_from_slice(&40u32.to_le_bytes());
    data[18..22].copy_from_slice(&width.to_le_bytes());
    data[22..26].copy_from_slice(&height.to_le_bytes());
    data[26..28].copy_from_slice(&1u16.to_le_bytes());
    data[28..30].copy_from_slice(&24u16.to_le_bytes());
    for y in 0..height {
        for x in 0..width {
            let p = (54 + y * stride + x * 3) as usize;
            data[p..p + 3].copy_from_slice(if x < width / 2 {
                &[0, 0, 255]
            } else {
                &[255, 0, 0]
            });
        }
    }
    data
}
#[test]
fn wic_decodes_real_bmp_and_scales_before_materializing_pixels() {
    let image = WicDecoder.decode(&bmp(2, 1)).unwrap();
    assert_eq!(image.width, 2);
    assert_eq!(image.height, 1);
    assert_eq!(image.pixels, vec![0xffff0000, 0xff0000ff]);
    let image = WicDecoder.decode(&bmp(2048, 2)).unwrap();
    assert_eq!((image.width, image.height), (1024, 1));
    assert_eq!(image.pixels.len(), 1024);
    image.validate().unwrap();
    assert!(WicDecoder.decode(b"not an image").is_err());
    let mut large = bmp(1, 1);
    large[18..22].copy_from_slice(&20000u32.to_le_bytes());
    assert!(WicDecoder.decode(&large).is_err());
}
#[test]
fn wic_png_alpha_is_premultiplied_before_entering_the_shared_cache() {
    fn chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(data);
        let mut crc = 0xffffffffu32;
        for byte in name.iter().chain(data) {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb88320u32 & (0u32.wrapping_sub(crc & 1)));
            }
        }
        out.extend_from_slice(&(!crc).to_be_bytes());
    }
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut png, b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
    let raw = [0u8, 255, 0, 0, 128, 0, 255, 0, 255];
    let mut zlib = vec![0x78, 0x01, 0x01, 9, 0, 0xf6, 0xff];
    zlib.extend_from_slice(&raw);
    let (mut a, mut b) = (1u32, 0u32);
    for byte in raw {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());
    chunk(&mut png, b"IDAT", &zlib);
    chunk(&mut png, b"IEND", &[]);
    let image = WicDecoder.decode(&png).unwrap();
    assert_eq!(image.pixels, vec![0x80800000, 0xff00ff00]);
    image.validate().unwrap();
}
