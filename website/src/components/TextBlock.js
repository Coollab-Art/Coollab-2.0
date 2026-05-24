import React from "react"
import style from "./TextBlock.module.css"
import { hexToRgbTriplet } from "./brandColor"

export default function ({
  imgSrc,
  caption,
  children,
  alignRight,
  large,
  accentColor,
  gradientOverlay,
  bare,
  featured,
}) {
  const imgHeight = large ? "320px" : "150px"
  const blockStyle = accentColor ? { "--accent-color": accentColor } : undefined
  return (
    <div
      className={`${style.block} ${alignRight && style.alignRight} ${
        accentColor ? style.accented : ""
      } ${featured ? style.featured : ""}`}
      style={blockStyle}
    >
      <div
        style={{
          fontStyle: "italic",
          fontSize: "12px",
        }}
        className={`${style.imageAndCaption} ${large ? style.imageLarge : ""}`}
      >
        {bare ? (
          <img
            src={imgSrc}
            className="coollab-card-fancy"
            style={{
              height: imgHeight,
              width: "auto",
              flexShrink: "0",
              ...(accentColor && {
                "--card-brand-rgb": hexToRgbTriplet(accentColor),
              }),
            }}
          />
        ) : (
          <div
            className={`${style.imageHoverWrap} ${
              gradientOverlay ? style.gradientOverlay : ""
            } coollab-card-fancy`}
            style={{
              height: imgHeight,
              ...(accentColor && {
                "--card-brand-rgb": hexToRgbTriplet(accentColor),
              }),
            }}
          >
            <img src={imgSrc} className={style.imageInner} />
          </div>
        )}
        <br />
        {caption}
      </div>
      <div
        style={{ marginTop: "5px" }}
        className={alignRight ? style.alignTextRight : style.alignTextLeft}
      >
        {children}
      </div>
    </div>
  )
}
