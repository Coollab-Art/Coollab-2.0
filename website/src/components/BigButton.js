import React from "react"
import style from "./BigButton.module.css"
import { hexToRgbTriplet } from "./brandColor"

export default function ({ icon, children, noCapsLock, fitContent, accentColor }) {
  const inlineStyle = {
    ...(fitContent && { width: "fit-content" }),
    ...(accentColor && { "--card-brand-rgb": hexToRgbTriplet(accentColor) }),
  }
  return (
    <div
      className={`${style.button} ${
        !noCapsLock && style.capsLock
      } coollab-card-fancy`}
      style={inlineStyle}
    >
      {React.cloneElement(icon, { className: style.icon })} {children}
    </div>
  )
}
