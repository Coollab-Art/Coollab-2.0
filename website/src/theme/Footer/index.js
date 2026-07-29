import React from "react"
import styles from "./styles.module.css"
import LinkExternal from "../../components/LinkExternal"
import LinkInternal from "../../components/LinkInternal"
import SocialLinks from "../../components/SocialLinks"

export default function Footer() {
  const year = new Date().getFullYear()

  return (
    <footer className={styles.footer}>
      <div className={styles.container}>
        {}
        <div className={styles.top}>
          <div>
            <LinkInternal to="/">
              <img
                src="/img/logo-text.webp"
                alt="Coollab Logo"
                className={styles.logo}
              />
            </LinkInternal>
            <SocialLinks
              className={styles.socials}
              itemClassName={styles.iconBtn}
            />
          </div>

          {/* Links */}
          <nav className={styles.links}>
            <div className={styles.col}>
              <h4>Tutorials</h4>
              <LinkInternal to="/Tutorials">Getting Started</LinkInternal>
              <LinkInternal to="/Tutorials/VJ/Output%20window">VJ</LinkInternal>
              <LinkInternal to="/Tutorials/Writing%20Nodes/Intro">
                Writing nodes
              </LinkInternal>
            </div>
            <div className={styles.col}>
              <h4>Contribute</h4>
              <LinkInternal to="/Contribute/Feedback">Feedback</LinkInternal>
              <LinkInternal to="/Contribute/Outreach">Outreach</LinkInternal>
              <LinkInternal to="/Contribute/Code">Code</LinkInternal>
              <LinkInternal to="/Contribute/Design">Design</LinkInternal>
              <LinkInternal to="/Contribute/Donations">Donations</LinkInternal>
            </div>
            <div className={styles.col}>
              <h4>Install</h4>
              <LinkInternal to="/Download">Download</LinkInternal>
            </div>
          </nav>
        </div>

        {/* Separator line */}
        <div className={styles.hr} />

        {/* Bottom */}
        <div className={styles.bottom}>
          <p className={styles.copy}>
            © {year} Coollab. Built with{" "}
            <LinkExternal to="https://docusaurus.io/">Docusaurus</LinkExternal>.{" "}
            Work illustrations by{" "}
            <LinkExternal to="https://storyset.com/work">Storyset</LinkExternal>
            .
          </p>
        </div>
      </div>
    </footer>
  )
}
