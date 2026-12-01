//! macOS `.icns` files: each image a PNG under the type code of its size.

/// The images of an `.icns`: type code and pixel size, the ones Apple's `iconutil` writes.
/// The `@2x` types hold the same pixels as the plain type of twice the size.
pub const TYPES: [(&[u8; 4], u32); 10] = [
    (b"icp4", 16),
    (b"icp5", 32),
    (b"ic07", 128),
    (b"ic08", 256),
    (b"ic09", 512),
    (b"ic10", 1024), // 512@2x
    (b"ic11", 32),   // 16@2x
    (b"ic12", 64),   // 32@2x
    (b"ic13", 256),  // 128@2x
    (b"ic14", 512),  // 256@2x
];

/// The pixel sizes an `.icns` is made of.
pub const SIZES: [u32; 7] = [16, 32, 64, 128, 256, 512, 1024];

/// An `.icns` file from PNG images by size; a type whose size is missing is left out.
pub fn write(png_of_size: impl Fn(u32) -> Option<Vec<u8>>) -> Vec<u8> {
    let mut body = Vec::new();
    for (code, size) in TYPES {
        let Some(png) = png_of_size(size) else { continue };
        body.extend_from_slice(code);
        body.extend((png.len() as u32 + 8).to_be_bytes());
        body.extend(png);
    }
    let mut out = b"icns".to_vec();
    out.extend((body.len() as u32 + 8).to_be_bytes());
    out.extend(body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_add_up() {
        let icns = write(|size| (size <= 64).then(|| vec![size as u8; size as usize]));
        assert_eq!(&icns[..4], b"icns");
        let total = u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize;
        assert_eq!(total, icns.len());
        let mut at = 8;
        let mut codes = Vec::new();
        while at < icns.len() {
            let len = u32::from_be_bytes(icns[at + 4..at + 8].try_into().unwrap()) as usize;
            codes.push(String::from_utf8_lossy(&icns[at..at + 4]).into_owned());
            at += len;
        }
        assert_eq!(at, icns.len());
        assert_eq!(codes, ["icp4", "icp5", "ic11", "ic12"]);
    }
}
