import React from "react"
import { hexToRgbTriplet } from "./brandColor"
import styles from "./HoverVideo.module.css"

// A video that behaves like a still picture until you hover it: it rests paused
// on its first frame, plays while hovered, and pauses again exactly where it got
// to, so the next hover carries on rather than snapping back.
//
// A video rather than an animated gif because a gif's playback position is not
// reachable from the DOM - it cannot be paused, and a hidden one keeps running,
// so it would jump on the second hover. Also roughly 20x smaller.
//
// The resting frame is the *first* frame, deliberately, rather than something
// seeked to on load: that seek races the metadata, and served from cache the
// event has usually already fired before React can listen, leaving the video on
// frame 0 regardless. So encode the clip to begin on the frame you want at rest.
// The ISF post shows one transition twice for this reason, the second export
// having its two images swapped, so each rests on a different picture.
//
// `width`/`height` are the video's real pixel size, declared so the box is the
// right shape before the metadata arrives (a <video> is 300x150 until then,
// which shifts the layout mid-load). Pass `mp4Src` for browsers without VP9.
//
// See `170-Hover Video Previews.md`.
export default function HoverVideo({
  src,
  mp4Src,
  width,
  height,
  className,
  accentColor,
}) {
  const video = React.useRef(null)
  const wrapStyle = accentColor
    ? { "--card-brand-rgb": hexToRgbTriplet(accentColor) }
    : undefined

  // Stop once it is scrolled away: pausing only on pointer-leave would leave it
  // decoding forever if the reader hovers and then scrolls off.
  React.useEffect(() => {
    const element = video.current
    if (!element || typeof IntersectionObserver === "undefined") return
    const observer = new IntersectionObserver(([entry]) => {
      if (!entry.isIntersecting) element.pause()
    })
    observer.observe(element)
    return () => observer.disconnect()
  }, [src])

  return (
    <div
      className={`${className || ""} ${styles.wrap} coollab-card-fancy`}
      style={wrapStyle}
      // Pointer rather than mouse events, so a tap counts as a hover too.
      // `play()` rejects if the browser declines; the video is muted so it
      // normally won't, and there is nothing to recover if it does.
      onPointerEnter={() => video.current?.play().catch(() => {})}
      onPointerLeave={() => video.current?.pause()}
    >
      <video
        ref={video}
        className={styles.video}
        muted
        loop
        playsInline
        preload="auto"
        width={width}
        height={height}
      >
        <source src={src} type="video/webm" />
        {mp4Src && <source src={mp4Src} type="video/mp4" />}
      </video>
    </div>
  )
}
