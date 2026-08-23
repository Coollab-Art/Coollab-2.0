import React from "react"
import style from "./MaxWidth.module.css"

export default function ({ percent, children }) {
  return (
    <div
      className={style.maxWidth}
      style={{ "--max-width-percent": `${percent}%` }}
    >
      {children}
    </div>
  )
}
