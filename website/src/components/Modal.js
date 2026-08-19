import React, { useEffect, useState } from "react"
import style from "./Modal.module.css"

// Keep in sync with the animation durations in Modal.module.css.
const ANIMATION_MS = 180

export default function Modal({ isOpen, onClose, children }) {
  const [render, setRender] = useState(isOpen)
  const [closing, setClosing] = useState(false)

  // Stay mounted through the exit animation, then unmount.
  useEffect(() => {
    if (isOpen) {
      setRender(true)
      setClosing(false)
      return
    }
    setClosing(true)
    const timeout = setTimeout(() => setRender(false), ANIMATION_MS)
    return () => clearTimeout(timeout)
  }, [isOpen])

  useEffect(() => {
    if (!render) return
    const onKey = (event) => {
      if (event.key === "Escape") onClose()
    }
    document.addEventListener("keydown", onKey)
    document.body.style.overflow = "hidden"
    return () => {
      document.removeEventListener("keydown", onKey)
      document.body.style.overflow = ""
    }
  }, [render, onClose])

  if (!render) return null

  const closingClass = closing ? ` ${style.closing}` : ""

  return (
    <div className={style.overlay + closingClass} onClick={onClose}>
      <div
        className={style.card + closingClass}
        onClick={(event) => event.stopPropagation()}
      >
        <button className={style.close} onClick={onClose} aria-label="Close">
          ×
        </button>
        {children}
      </div>
    </div>
  )
}
