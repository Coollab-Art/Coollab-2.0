import React from "react"
import { FaHeart } from "react-icons/fa"
import BigButton from "./BigButton"
import LinkInternal from "./LinkInternal"
import { BRAND } from "./brandColor"

export default function () {
  return (
    <LinkInternal to="/Contribute/Donations" noDecoration>
      <BigButton icon={<FaHeart />} noCapsLock accentColor={BRAND.blue}>
        Consider donating?
      </BigButton>
    </LinkInternal>
  )
}
