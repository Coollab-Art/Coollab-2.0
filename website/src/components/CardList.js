import React from "react"
import style from "./CardList.module.css"
import LinkExternal from "./LinkExternal"
import LinkInternal from "./LinkInternal"
import { hexToRgbTriplet, BRAND } from "./brandColor"

// Only pass accentColor if you want to overwrite the one that will be set by CardList automatically
export function Card({
  icon,
  internalLink,
  externalLink,
  accentColor,
  compactCards,
  children,
}) {
  const cardStyle = {
    "--card-brand-rgb": hexToRgbTriplet(accentColor),
  }
  const cardContent = (
    <div className={`${style.card} coollab-card-fancy`} style={cardStyle}>
      <div className={style.cardIcon}>{icon}</div>
      <div
        className={`${style.cardText} ${
          !compactCards && style.notCompactCardText
        }`}
      >
        {/* Colorize all <b> tags */}
        {React.Children.map(children, (child) => {
          if (child.type === "b") {
            return React.cloneElement(child, {
              style: { ...child.props.style, color: accentColor },
            })
          }
          return child
        })}
      </div>
    </div>
  )

  return internalLink ? (
    <LinkInternal to={internalLink} style={{ textDecoration: "none" }}>
      {cardContent}
    </LinkInternal>
  ) : externalLink ? (
    <LinkExternal to={externalLink} style={{ textDecoration: "none" }}>
      {cardContent}
    </LinkExternal>
  ) : (
    <div>{cardContent}</div>
  )
}

export function CardList({ children, centered, compactCards }) {
  const accentColors = [BRAND.peach, BRAND.purple, BRAND.blue]

  return (
    <div className={`${style.cardList} ${centered && style.centered}`}>
      {/* Add accentColor property to all children (which should be Card components) */}
      {React.Children.map(children, (child, i) => {
        const accentColor = child.props.accentColor || accentColors[i % 3]
        return React.cloneElement(child, { compactCards, accentColor })
      })}
    </div>
  )
}
