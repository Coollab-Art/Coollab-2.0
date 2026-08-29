import React from "react"
import style from "./TextBlock.module.css"
import { hexToRgbTriplet, textSafe } from "./brandColor"

export default function ({
  imgSrc,
  media,
  caption,
  children,
  alignRight,
  large,
  accentColor,
  gradientOverlay,
  bare,
  featured,
}) {
  // `--accent-color` only ever colors the title text, so it takes the
  // text-safe variant; the image border below uses the true brand color.
  const blockStyle = accentColor
    ? { "--accent-color": textSafe(accentColor) }
    : undefined
  // The image border and hover shadow use the true brand color.
  const imageStyle = accentColor
    ? { "--card-brand-rgb": hexToRgbTriplet(accentColor) }
    : undefined
  // The first child must be the section heading (a markdown `##`). It gets its
  // own grid area so mobile can reorder to title / image / body, while staying
  // a real markdown heading (right-sidebar TOC + anchor links).
  const [title, ...body] = React.Children.toArray(children)
  const classes = [
    style.block,
    alignRight && style.alignRight,
    featured && style.featured,
  ]
    .filter(Boolean)
    .join(" ")
  return (
    <div className={classes} style={blockStyle}>
      <div className={style.title}>{title}</div>
      <div
        style={{
          fontStyle: "italic",
          fontSize: "12px",
        }}
        className={`${style.imageAndCaption} ${large ? style.imageLarge : ""}`}
      >
        {/* `media` is the escape hatch for anything that isn't one plain
            picture - several of them, or a <HoverVideo>. Laid out in a row, and
            it brings its own hover treatment, so no wrapper here. */}
        {media ? (
          <div className={style.mediaRow}>{media}</div>
        ) : bare ? (
          <img src={imgSrc} className="coollab-card-fancy" style={imageStyle} />
        ) : (
          <div
            className={`${style.imageHoverWrap} ${
              gradientOverlay ? style.gradientOverlay : ""
            } coollab-card-fancy`}
            style={imageStyle}
          >
            <img src={imgSrc} className={style.imageInner} />
          </div>
        )}
        <br />
        {caption}
      </div>
      <div className={style.body}>{body}</div>
    </div>
  )
}
