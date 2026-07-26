import React, { useState } from "react"
import style from "./Download.module.css"
import Layout from "@theme/Layout"
import DownloadButtons from "../components/DownloadButtons"
import SectionTitle from "../components/SectionTitle"
import Spacer from "../components/Spacer"
import DonateButton from "../components/DonateButton"
import JoinDiscordButton from "../components/JoinDiscordButton"
import LinkInternal from "../components/LinkInternal"
import BigButton from "../components/BigButton"
import Modal from "../components/Modal"
import { MobileOnly } from "../components/Responsive"
import { FaGraduationCap } from "react-icons/fa"
import { BRAND } from "../components/brandColor"

export default function DownloadPage() {
  const [hasDownloaded, setHasDownloaded] = useState(false)
  return (
    <Layout
      title="Download"
      description="Install Coollab for Windows, Linux or MacOS"
      image="/img/page-download.webp"
    >
      <div className={style.downloadWrapper}>
        {/* Left: Background image */}
        <div className={style.downloadImage}>
          <img src="/img/download.jpg"></img>
        </div>

        {/* Right: Download Section */}
        <main className={style.downloadContent}>
          <MobileOnly>
            <Spacer height="1.2rem" />
          </MobileOnly>
          <SectionTitle fontSize="3.5rem" mobileFontSize="2.5rem">
            Install Coollab
          </SectionTitle>
          <Spacer height="2.4rem" />
          <DownloadButtons onDownload={() => setHasDownloaded(true)} />
        </main>
      </div>

      <Modal isOpen={hasDownloaded} onClose={() => setHasDownloaded(false)}>
        <SectionTitle fontSize="2rem" mobileFontSize="1.6rem">
          Your download is starting!
        </SectionTitle>
        <Spacer height="0.6rem" />
        <div>New to Coollab? Start with the tutorials:</div>
        <Spacer height="1.4rem" />
        <div className={style.modalButtons}>
          <LinkInternal to="/Tutorials" noDecoration>
            <BigButton
              icon={<FaGraduationCap />}
              noCapsLock
              accentColor={BRAND.peach}
            >
              Getting Started
            </BigButton>
          </LinkInternal>
          <JoinDiscordButton />
          <DonateButton />
        </div>
      </Modal>
    </Layout>
  )
}
