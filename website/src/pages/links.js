import React from "react"
import Layout from "@theme/Layout"
import LinkExternal from "../components/LinkExternal"
import SectionTitle from "../components/SectionTitle"
import Spacer from "../components/Spacer"
import { SOCIAL_ICONS } from "../components/SocialLinks"
import { LINKS } from "../links"
import style from "./links.module.css"

export default function LinksPage() {
  return (
    <Layout
      title="Links"
      description="All our links"
      image="/img/page-links.webp"
    >
      <div className={style.wrapper}>
        <SectionTitle fontSize="3rem" mobileFontSize="2.2rem">
          Find us everywhere
        </SectionTitle>
        <Spacer height="2.4rem" />
        <div className={style.grid}>
          {LINKS.map(({ key, label, url }) => {
            const Icon = SOCIAL_ICONS[key]
            return (
              <LinkExternal
                key={key}
                to={url}
                noDecoration
                aria-label={label}
                className={`${style.card} coollab-card-fancy coollab-card-cycle`}
              >
                <span className={style.icon}>
                  <Icon />
                </span>
                <span className={style.label}>{label}</span>
              </LinkExternal>
            )
          })}
        </div>
      </div>
    </Layout>
  )
}
