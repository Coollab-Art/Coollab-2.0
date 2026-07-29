import React from "react"
import { FaEllipsis } from "react-icons/fa6"
import ComponentTypes from "@theme-original/NavbarItem/ComponentTypes"
import SocialLinks from "@site/src/components/SocialLinks"
import LinkInternal from "@site/src/components/LinkInternal"
import { NAVBAR_LINKS } from "@site/src/links"

// Registers `{ type: "custom-socials" }` as a navbar item, rendering the shared
// SocialLinks component (react-icons from links.js) instead of hardcoded SVGs.
// Only the `navbar: true` links appear here; the trailing "..." links to the
// /links page (all of them); the footer shows them all directly.
function NavbarSocials() {
  return (
    <SocialLinks
      className="navbar-socials"
      itemClassName="iconBtn"
      items={NAVBAR_LINKS}
    >
      <LinkInternal
        to="/links"
        className="iconBtn icon-tooltip"
        aria-label="All our links"
        data-tooltip="All our links"
      >
        <FaEllipsis />
      </LinkInternal>
    </SocialLinks>
  )
}

export default {
  ...ComponentTypes,
  "custom-socials": NavbarSocials,
}
