import React from "react"
import style from "./Contributor.module.css"
import LinkExternal from "./LinkExternal"

export default function ({ name, pictureSrc, github_name, link, roles }) {
  const cardClassName = `${style.contributorCard} coollab-card-fancy coollab-card-cycle`
  const inner = (
    <>
      <img
        className={style.contributorAvatar}
        src={
          pictureSrc || `https://avatars.githubusercontent.com/${github_name}`
        }
        alt={name}
      />
      <div>
        <div className={style.contributorName}>{name}</div>
        <div className={style.contributorRoles}>{roles.join(", ")}</div>
      </div>
    </>
  )
  return link ? (
    <LinkExternal to={link} className={cardClassName} noDecoration>
      {inner}
    </LinkExternal>
  ) : (
    <div className={cardClassName}>{inner}</div>
  )
}
