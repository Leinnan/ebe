//! The icon of a program at the sizes systems ask for, made from one square PNG.
//!
//! A size is made by scaling the PNG down with a Lanczos filter; one larger than the PNG is
//! not made. What was made is kept in `.ebe/build/app/`, by the hash of the PNG.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Bump when the images made change for the same PNG.
const VERSION: &str = "1";

/// The icon of a program: the PNG it is made from, and the sizes made from it so far.
pub struct Icon {
    source: Vec<u8>,
    side: u32,
    dir: PathBuf,
    decoded: Option<image::RgbaImage>,
    made: BTreeMap<u32, Vec<u8>>,
}

impl Icon {
    /// The icon in the PNG at `path`, with what is made of it kept under `cache`.
    pub fn open(path: &Path, cache: &Path) -> Result<Icon, String> {
        let source = std::fs::read(path)
            .map_err(|e| format!("cannot read the icon `{}`: {e}", path.display()))?;
        let (w, h) = crate::metadata::png_size(&source)
            .ok_or_else(|| format!("the icon `{}` is not a PNG file", path.display()))?;
        if w != h {
            return Err(format!(
                "the icon `{}` is {w}x{h} pixels; an icon is square",
                path.display()
            ));
        }
        let hash = blake3::hash(&source).to_hex().to_string();
        let dir = cache.join(format!("icon-{}-{VERSION}", &hash[..24]));
        Ok(Icon { source, side: w, dir, decoded: None, made: BTreeMap::new() })
    }

    /// The width (and height) of the PNG.
    pub fn side(&self) -> u32 {
        self.side
    }

    /// The hash of the PNG.
    pub fn hash(&self) -> [u8; 32] {
        *blake3::hash(&self.source).as_bytes()
    }

    /// The icon as a PNG of `size` pixels, or `None` when the PNG is smaller.
    pub fn png(&mut self, size: u32) -> Result<Option<Vec<u8>>, String> {
        if size > self.side {
            return Ok(None);
        }
        if size == self.side {
            return Ok(Some(self.source.clone()));
        }
        if let Some(png) = self.made.get(&size) {
            return Ok(Some(png.clone()));
        }
        let file = self.dir.join(format!("{size}.png"));
        if let Ok(png) = std::fs::read(&file)
            && crate::metadata::png_size(&png) == Some((size, size))
        {
            self.made.insert(size, png.clone());
            return Ok(Some(png));
        }
        let decoded = match &self.decoded {
            Some(decoded) => decoded,
            None => {
                let image =
                    image::load_from_memory_with_format(&self.source, image::ImageFormat::Png)
                        .map_err(|e| format!("cannot read the icon: {e}"))?;
                self.decoded.insert(image.to_rgba8())
            }
        };
        let scaled =
            image::imageops::resize(decoded, size, size, image::imageops::FilterType::Lanczos3);
        let mut png = Vec::new();
        scaled
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| format!("cannot write the icon at {size} pixels: {e}"))?;
        let _ = std::fs::create_dir_all(&self.dir);
        let temporary = file.with_extension(format!("png.{}.tmp", std::process::id()));
        if std::fs::write(&temporary, &png).is_ok() && std::fs::rename(&temporary, &file).is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        self.made.insert(size, png.clone());
        Ok(Some(png))
    }

    /// The icon as a PNG of exactly `size` pixels: scaled up when the PNG is smaller, for
    /// the systems that take one size and no other.
    pub fn exactly(&mut self, size: u32) -> Result<Vec<u8>, String> {
        if let Some(png) = self.png(size)? {
            return Ok(png);
        }
        let image = image::load_from_memory_with_format(&self.source, image::ImageFormat::Png)
            .map_err(|e| format!("cannot read the icon: {e}"))?;
        let scaled = image::imageops::resize(
            &image.to_rgba8(),
            size,
            size,
            image::imageops::FilterType::Lanczos3,
        );
        let mut png = Vec::new();
        scaled
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| format!("cannot write the icon at {size} pixels: {e}"))?;
        Ok(png)
    }

    /// The icon at each of `sizes` the PNG is large enough for.
    pub fn pngs(&mut self, sizes: &[u32]) -> Result<Vec<(u32, Vec<u8>)>, String> {
        let mut out = Vec::new();
        for size in sizes {
            if let Some(png) = self.png(*size)? {
                out.push((*size, png));
            }
        }
        Ok(out)
    }

    /// An `.ico` file of the icon.
    pub fn ico(&mut self) -> Result<Vec<u8>, String> {
        let pngs = self.pngs(&super::ico::SIZES)?;
        Ok(super::ico::write(&pngs.iter().map(|(s, p)| (*s, p.as_slice())).collect::<Vec<_>>()))
    }

    /// An `.icns` file of the icon.
    pub fn icns(&mut self) -> Result<Vec<u8>, String> {
        let pngs: BTreeMap<u32, Vec<u8>> = self.pngs(&super::icns::SIZES)?.into_iter().collect();
        Ok(super::icns::write(|size| pngs.get(&size).cloned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square_png(side: u32) -> Vec<u8> {
        let image =
            image::RgbaImage::from_fn(side, side, |x, y| image::Rgba([x as u8, y as u8, 128, 255]));
        let mut png = Vec::new();
        image.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        png
    }

    #[test]
    fn sizes_are_made_once_and_never_larger_than_the_png() {
        let dir = std::env::temp_dir().join(format!("ebe-icon-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("icon.png"), square_png(300)).unwrap();
        let mut icon = Icon::open(&dir.join("icon.png"), &dir.join("cache")).unwrap();
        assert_eq!(icon.side(), 300);
        let made = icon.pngs(&[16, 256, 300, 512]).unwrap();
        let sizes: Vec<u32> = made.iter().map(|(s, _)| *s).collect();
        assert_eq!(sizes, [16, 256, 300]);
        for (size, png) in &made {
            assert_eq!(crate::metadata::png_size(png), Some((*size, *size)));
        }
        // kept for the next time
        assert!(icon.dir.join("16.png").is_file());
        let mut again = Icon::open(&dir.join("icon.png"), &dir.join("cache")).unwrap();
        assert_eq!(again.png(16).unwrap(), Some(made[0].1.clone()));
        assert!(again.decoded.is_none());
        let ico = again.ico().unwrap();
        assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 7);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_icon_is_square() {
        let dir = std::env::temp_dir().join(format!("ebe-icon-wide-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wide = image::RgbaImage::new(300, 200);
        let mut png = Vec::new();
        wide.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        std::fs::write(dir.join("wide.png"), png).unwrap();
        let error = Icon::open(&dir.join("wide.png"), &dir).err().unwrap();
        assert!(error.contains("300x200"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
