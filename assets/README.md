# Ebe Brand & Graphics Assets

Ebe's visual identity pairs an expressive 2D cel-shaded **Alpine Ibex** mascot with a minimal, symmetric **geometric Ibex emblem** (its curving horns echoing the `e·b·e` palindrome silhouette).

## Asset catalog

| Asset | Preview / Path | Format & Size | Intended Use |
|---|---|---|---|
| **Mascot** | [`mascot/ebe-mascot.png`](mascot/ebe-mascot.png) | Transparent PNG, `1024×1024` | Docs, blog posts, stickers, presentations |
| **Primary Icon** | [`icon/ebe-icon.svg`](icon/ebe-icon.svg) | Scalable SVG (`512×512`) | Standalone emblem on light or dark surfaces |
| **App / Avatar Icon** | [`icon/ebe-icon-app.svg`](icon/ebe-icon-app.svg) | Scalable SVG (`512×512`) | GitHub org/repo avatar, desktop & editor icons |
| **Monochrome Icon** | [`icon/ebe-icon-mono.svg`](icon/ebe-icon-mono.svg) | Scalable SVG (`currentColor`) | Single-color badges, file icons, footers |
| **Raster Icons** | `icon/ebe-icon-{16,32,64,128,256,512}.png` | Transparent PNGs | Favicons, web manifests, UI toolbars |
| **Favicon** | [`icon/favicon.ico`](icon/favicon.ico) | Multi-res ICO (`16`, `32`, `48`) | Website & docs browser favicon |
| **README Hero** | [`readme/hero-light.png`](readme/hero-light.png) · [`readme/hero-dark.png`](readme/hero-dark.png) | Retina PNG, `1600×440` | Adaptive GitHub README header (`<picture>`) |
| **Architecture Diagram** | [`readme/pipeline-light.svg`](readme/pipeline-light.svg) · [`readme/pipeline-dark.svg`](readme/pipeline-dark.svg) | Self-contained SVG (`960×340`) | Compiler pipeline & warm daemon schematic |
| **Social Preview** | [`social/github-social-preview.png`](social/github-social-preview.png) | PNG, `1280×640` | GitHub repository Settings → Social preview |

## Color palette — *Nordic Slate & Forge Amber*

| Role | Name | Hex |
|---|---|---|
| Primary Dark | Deep Alpine Slate | `#141923` |
| Elevated Dark | Granite Slate | `#202838` |
| Primary Accent | Forge Amber | `#F2A541` |
| Secondary Accent | Rust-Copper Terracotta | `#D95D39` |
| Light Coat / Text | Alpine Bone | `#F4EFE6` |
| Light Surface | Glacier Mist | `#F6F8FA` |
| Structural Muted | Mountain Steel | `#64748B` |

## Regenerating raster icons from SVG

```bash
for sz in 16 32 64 128 256 512; do
  rsvg-convert -w "$sz" -h "$sz" assets/icon/ebe-icon-app.svg -o "assets/icon/ebe-icon-${sz}.png"
done

rsvg-convert -w 48 -h 48 assets/icon/ebe-icon-app.svg -o /tmp/ebe-icon-48.png
magick assets/icon/ebe-icon-16.png assets/icon/ebe-icon-32.png /tmp/ebe-icon-48.png assets/icon/favicon.ico
rm -f /tmp/ebe-icon-48.png
```
