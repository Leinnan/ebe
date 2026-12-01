//! Windows `.ico` files and the `RT_ICON` / `RT_GROUP_ICON` resources made of the same
//! entries. Every image is a PNG, which Windows reads at every size since Vista.

/// The sizes an `.ico` holds: what Explorer, the taskbar and title bars ask for.
pub const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

/// The byte of a directory entry that holds a width or height: 256 is written as 0.
fn dimension(size: u32) -> u8 {
    if size >= 256 { 0 } else { size as u8 }
}

/// An `.ico` file of square PNG images, each with its size.
pub fn write(images: &[(u32, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(0u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend((images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, png) in images {
        out.push(dimension(*size));
        out.push(dimension(*size));
        out.push(0); // colours in a palette: none
        out.push(0);
        out.extend(1u16.to_le_bytes()); // planes
        out.extend(32u16.to_le_bytes()); // bits per pixel
        out.extend((png.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in images {
        out.extend_from_slice(png);
    }
    out
}

/// The directory of an icon group resource: the entries of an `.ico`, each naming the
/// `RT_ICON` resource with the image by its id (`first_id`, the next, ...).
pub fn group(images: &[(u32, &[u8])], first_id: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(0u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend((images.len() as u16).to_le_bytes());
    for (i, (size, png)) in images.iter().enumerate() {
        out.push(dimension(*size));
        out.push(dimension(*size));
        out.push(0);
        out.push(0);
        out.extend(1u16.to_le_bytes());
        out.extend(32u16.to_le_bytes());
        out.extend((png.len() as u32).to_le_bytes());
        out.extend((first_id + i as u16).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u16_at(b: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([b[at], b[at + 1]])
    }
    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
    }

    #[test]
    fn entries_point_at_their_images() {
        let small = b"\x89PNG small".as_slice();
        let large = b"\x89PNG large image".as_slice();
        let ico = write(&[(16, small), (256, large)]);
        assert_eq!((u16_at(&ico, 0), u16_at(&ico, 2), u16_at(&ico, 4)), (0, 1, 2));
        // the second entry: 256 is written as 0
        assert_eq!((ico[6 + 16], ico[6 + 16 + 1]), (0, 0));
        assert_eq!(ico[6], 16);
        for (i, png) in [small, large].iter().enumerate() {
            let entry = 6 + 16 * i;
            let (len, at) = (u32_at(&ico, entry + 8) as usize, u32_at(&ico, entry + 12) as usize);
            assert_eq!(&ico[at..at + len], *png);
        }
    }

    #[test]
    fn groups_name_icons_by_id() {
        let group = group(&[(32, b"abc"), (48, b"defg")], 7);
        assert_eq!(group.len(), 6 + 14 * 2);
        assert_eq!(u16_at(&group, 6 + 12), 7);
        assert_eq!(u16_at(&group, 6 + 14 + 12), 8);
        assert_eq!(u32_at(&group, 6 + 14 + 8), 4);
    }
}
