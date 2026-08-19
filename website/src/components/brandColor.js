// Coollab brand colors. Single source of truth — mirrors the
// `--brand-peach / --brand-purple / --brand-blue` CSS vars in
// `src/css/custom.css`. Use these constants in JS/JSX instead of
// hardcoding the hex values.
export const BRAND = Object.freeze({
  peach: "#f4ad7f",
  purple: "#8656d7",
  blue: "#30a7f5",
})

// Text-safe variants. Use these whenever a brand color is applied to *text* or
// an icon - never `BRAND` directly. On our dark backgrounds the brand purple
// only reaches ~3.1:1, which fails WCAG AA for normal text, so it is lightened
// here. Peach and blue already pass and are unchanged, so the three stay a set.
// Graphics (borders, shadows, gradients, fills) keep the true `BRAND` colors.
export const BRAND_TEXT = Object.freeze({
  peach: "#f4ad7f",
  purple: "#9e77df",
  blue: "#30a7f5",
})

// Maps a brand color to its text-safe variant; passes anything else through.
export function textSafe(hex) {
  if (typeof hex !== "string") return hex
  return hex.toLowerCase() === BRAND.purple ? BRAND_TEXT.purple : hex
}

// RGB triplets (no `rgb()` wrapper), useful for inline
// `--card-brand-rgb` CSS var injection so the shared
// `.coollab-card-fancy:hover` shadow picks up the right tint.
export const BRAND_RGB = Object.freeze({
  peach: "244, 173, 127",
  purple: "134, 86, 215",
  blue: "48, 167, 245",
})

// Convert a hex color string ("#F4AD7F" / "#fff" / "F4AD7F") to an
// "r, g, b" triplet string, suitable for use inside `rgba(var(--x), <alpha>)`.
// Returns null for invalid input (caller can leave the CSS var unset and the
// .coollab-card-fancy default kicks in).
export function hexToRgbTriplet(hex) {
  if (!hex || typeof hex !== "string") return null
  let value = hex.trim().replace(/^#/, "")
  if (value.length === 3) {
    value = value
      .split("")
      .map((c) => c + c)
      .join("")
  }
  if (value.length !== 6 || /[^0-9a-fA-F]/.test(value)) return null
  const r = parseInt(value.slice(0, 2), 16)
  const g = parseInt(value.slice(2, 4), 16)
  const b = parseInt(value.slice(4, 6), 16)
  return `${r}, ${g}, ${b}`
}
