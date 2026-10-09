# Coollab — brand assets

Canonical visual assets for communication work. The full image/video dump lives on the Google Drive; this folder holds only the small, always-reach-for-it assets.

## In this folder

- `logo_512x512.png` - the logo mark, at 512x512 so it can be downscaled on the fly to whatever size a platform needs.
- `logo.png` - the logo mark at full resolution (2360x2360), the shape filling the canvas.
- `logo_LARGE_Color_BG-transparent_Coollab.png` - the logo mark with margin around it (3840x3840), transparent background.
- `logo_LARGE_Color_BG-dark_Coollab.png` - the same on the brand's dark background.

The app icons in `src/apps/editor/app-resources/icons/` are generated from these by `scripts/generate_icons.py`.
- `banner.jpg` - the banner, **with** the Coollab text. Use this one by default.
- `banner no-text.jpg` - the banner **without** text. Only for when the banner serves as a background for other content/text on top.

## Elsewhere in the repo (reference in place, not duplicated)

- **Photos** (VJ sets, workshops): `communication/deliverables/1-communale-2026-application/images/` (`v1-coollab.jpg`, `v2-workshop.jpg`, `v3-club.jpg`).

## On the drive

Many other illustrations, picked manually whenever we need to illustrate one specific thing.

## Brand palette

| Color  | Hex       |
| ------ | --------- |
| Peach  | `#f4ad7f` |
| Purple | `#8656d7` |
| Blue   | `#30a7f5` |

Signature gradient: `linear-gradient(135deg, #f4ad7f 0%, #8656d7 50%, #30a7f5 100%)` (peach -> purple -> blue).

Dark backgrounds used in deliverables: page `#0E0E14`, sheet/card `#1B1B24`, light accent `#E8E3F2`.

## Typography

- **Display / headings**: Space Grotesk
- **Body**: Inter

(The website is the source of truth for exact usage: `website/src/components/brandColor.js` and `website/src/css/custom.css`.)
