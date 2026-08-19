import React from "react"
import {
  FaDiscord,
  FaInstagram,
  FaLinkedin,
  FaMastodon,
  FaGithub,
  FaEnvelope,
  FaPatreon,
  FaYoutube,
  FaEtsy,
} from "react-icons/fa"
import { FaXTwitter, FaBluesky } from "react-icons/fa6"
import LinkExternal from "./LinkExternal"
import { LINKS } from "../links"

export const SOCIAL_ICONS = {
  discord: FaDiscord,
  instagram: FaInstagram,
  mastodon: FaMastodon,
  bluesky: FaBluesky,
  twitter: FaXTwitter,
  youtube: FaYoutube,
  linkedin: FaLinkedin,
  patreon: FaPatreon,
  etsy: FaEtsy,
  github: FaGithub,
  email: FaEnvelope,
}

// Renders social links from `links.js`, in order. Shared by the footer (all
// links) and the navbar (the `navbar: true` subset), so both stay in sync.
export default function SocialLinks({
  className,
  itemClassName,
  items = LINKS,
  children,
}) {
  return (
    <div className={className}>
      {items.map(({ key, label, url }) => {
        const Icon = SOCIAL_ICONS[key]
        return (
          <LinkExternal
            key={key}
            to={url}
            className={`${itemClassName} icon-tooltip`}
            aria-label={label}
            data-tooltip={label}
          >
            <Icon />
          </LinkExternal>
        )
      })}
      {children}
    </div>
  )
}
