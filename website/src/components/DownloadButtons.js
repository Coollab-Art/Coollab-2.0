import React from "react"
import style from "./DownloadButtons.module.css"
import { FaWindows, FaApple, FaLinux } from "react-icons/fa"
import FFmpegLegalNotice from "./FFmpegLegalNotice"
import CodeBlock from "@theme/CodeBlock"
import BigButton from "./BigButton"
import LinkExternal from "./LinkExternal"
import LinkDownload from "./LinkDownload"
import Tooltip from "./Tooltip"
import { BRAND } from "./brandColor"

const RELEASE_BASE =
  "https://github.com/coollab-art/launcher/releases/latest/download"

export default function ({ onDownload }) {
  return (
    <>
      <div className={style.buttonsRow}>
        {/* Windows */}
        <LinkDownload
          to={`${RELEASE_BASE}/Coollab-Launcher-Windows.exe`}
          noDecoration
          onClick={onDownload}
        >
          <BigButton icon={<FaWindows />} accentColor={BRAND.peach}>
            Windows
          </BigButton>
        </LinkDownload>
        {/* Linux */}
        <Tooltip
          text={
            <>
              If you need help running the AppImage,
              <br />
              check out{" "}
              <LinkExternal to="https://appimage.org/">
                the official AppImage website
              </LinkExternal>
              <br />
              <br />
              Also, you might need to
              <CodeBlock inline>sudo apt install libegl1-mesa-dev</CodeBlock>
            </>
          }
        >
          <LinkDownload
            to={`${RELEASE_BASE}/Coollab-Launcher.AppImage`}
            noDecoration
            onClick={onDownload}
          >
            <BigButton icon={<FaLinux />} accentColor={BRAND.purple}>
              Linux
            </BigButton>
          </LinkDownload>
        </Tooltip>
        {/* MacOS */}
        <LinkDownload
          to={`${RELEASE_BASE}/Coollab-Launcher-MacOS.zip`}
          noDecoration
          onClick={onDownload}
        >
          <BigButton icon={<FaApple />} accentColor={BRAND.blue}>
            MacOS
          </BigButton>
        </LinkDownload>
      </div>{" "}
      <FFmpegLegalNotice />
    </>
  )
}
