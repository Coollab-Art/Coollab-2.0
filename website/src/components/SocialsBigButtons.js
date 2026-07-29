import React from "react"
import style from "./SocialsBigButtons.module.css"
import { FaInstagram, FaDiscord } from "react-icons/fa"
import { FaBluesky } from "react-icons/fa6"
import LinkExternal from "./LinkExternal"
import LinkInternal from "./LinkInternal"
import BigButton from "./BigButton"
import { BRAND } from "./brandColor"
import { linkFor } from "../links"

export default function () {
  return (
    <>
      <div className={style.buttonsRow}>
      <LinkExternal to={linkFor("instagram")} noDecoration>
        <BigButton icon={<FaInstagram />} accentColor={BRAND.peach}>
          Instagram
        </BigButton>
      </LinkExternal>
      <LinkExternal to={linkFor("discord")} noDecoration>
        <BigButton icon={<FaDiscord />} accentColor={BRAND.purple}>
          Discord
        </BigButton>
      </LinkExternal>
      <LinkExternal to={linkFor("bluesky")} noDecoration>
        <BigButton icon={<FaBluesky />} accentColor={BRAND.blue}>
          Bluesky
        </BigButton>
      </LinkExternal>
      </div>
      <div className={style.seeAll}>
        <LinkInternal to="/links">See all our links →</LinkInternal>
      </div>
    </>
  )
}
