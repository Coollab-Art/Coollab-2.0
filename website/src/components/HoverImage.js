import React from "react"
import Image from "./Image"
import { hexToRgbTriplet } from "./brandColor"
import styles from "./HoverImage.module.css"

// Big page image with the shared card hover treatment: lift + tinted shadow
// on the wrapper, rounded corners + overflow clip.
// Pass `accentColor` (hex) to set the brand color for the hover shadow.
export default function HoverImage({ src, className, noSmall, alt, accentColor }) {
  const wrapStyle = accentColor
    ? { "--card-brand-rgb": hexToRgbTriplet(accentColor) }
    : undefined
  return (
    <div
      className={`${className || ""} ${styles.wrap} coollab-card-fancy`}
      style={wrapStyle}
    >
      <Image
        src={src}
        alt={alt}
        noSmall={noSmall}
        className={styles.image}
      />
    </div>
  )
}
