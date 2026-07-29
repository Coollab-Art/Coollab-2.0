import React from "react"
import styles from "./Timeline.module.css"
import Image from "./Image"
import { hexToRgbTriplet, BRAND, textSafe } from "./brandColor"

export default function () {
  return (
    <Timeline>
      <Step img="/img/tuto1.webp">
        Start with a<br />
        <b>Shape</b> or an <b>Image</b>
      </Step>
      <Step img="/img/tuto2.webp">
        Add some
        <br />
        <b>Modifiers</b>
      </Step>
      <Step img="/img/tuto3.webp">
        {/* <b>Colorize</b>! */}
        <b>Post-Process</b>
        <br />
        the result
      </Step>
    </Timeline>
  )
}

function StepImage({ src, accentColor }) {
  return (
    <div
      className={`${styles.imageWrap} coollab-card-fancy`}
      style={{ "--card-brand-rgb": hexToRgbTriplet(accentColor) }}
    >
      <Image src={src} alt={src} className={styles.image} />
    </div>
  )
}

function Dot({ accentColor }) {
  return (
    <CenterInCell>
      <div className={styles.dot} style={{ backgroundColor: accentColor }} />
    </CenterInCell>
  )
}

function Number({ stepNumber, accentColor }) {
  return (
    <CenterInCell>
      <div className={styles.number} style={{ color: textSafe(accentColor) }}>
        {stepNumber}
      </div>
    </CenterInCell>
  )
}

function Text({ children, accentColor }) {
  return (
    <CenterInCell vertically>
      <div className={styles.text}>
        {/* Colorize all <b> tags */}
        {React.Children.map(children, (child) => {
          if (child.type === "b") {
            return React.cloneElement(child, {
              // Text-safe variant - the raw brand purple fails AA here.
              style: { ...child.props.style, color: textSafe(accentColor) },
            })
          }
          return child
        })}
      </div>
    </CenterInCell>
  )
}

// Only pass accentColor if you want to overwrite the one that will be set by CardList automatically
function Step({ img, accentColor, stepNumber, children }) {
  return (
    <>
      <StepImage src={img} accentColor={accentColor} />
      <Dot accentColor={accentColor} />
      <Number stepNumber={stepNumber} accentColor={accentColor} />
      <Text accentColor={accentColor}>{children}</Text>
    </>
  )
}

// TODO(Website2) find a way for the line to automatically start and stop on first and last bullets ? instead of just hardcoding a size

function Timeline({ children }) {
  const accentColors = [BRAND.peach, BRAND.purple, BRAND.blue]
  return (
    <>
      <div className={styles.timeline}>
        {React.Children.map(children, (child, i) => {
          const accentColor = child.props.accentColor || accentColors[i % 3]
          return React.cloneElement(child, {
            accentColor,
            stepNumber: i + 1,
            isFirstStep: i === 0,
            isLastStep: i === children.length - 1,
          })
        })}
      </div>
    </>
  )
}

function CenterInCell({ children, vertically }) {
  return (
    <div
      className={
        vertically ? styles.centerVerticallyInCell : styles.centerInCell
      }
    >
      {children}
    </div>
  )
}
