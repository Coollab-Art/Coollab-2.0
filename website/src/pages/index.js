import React from "react"
import Layout from "@theme/Layout"
import Head from "@docusaurus/Head"
import Spacer from "../components/Spacer"
import Timeline from "../components/Timeline"
import GalleryPreview from "../components/GalleryPreview"
import YoutubeVideo from "../components/YoutubeVideo"
import LiveVisualsCards from "../components/LiveVisualsCards"
import Hero from "../components/Hero"
import SocialsBigButtons from "../components/SocialsBigButtons"
import SectionTitle from "../components/SectionTitle"
import CenterH, { CenterText } from "../components/CenterH"
import ImageGrid from "../components/ImageGrid"
import Image from "../components/Image"
import HoverImage from "../components/HoverImage"
import { BRAND, BRAND_RGB } from "../components/brandColor"
import LinkInternal from "../components/LinkInternal"
import style from "./index.module.css"
import { DesktopOnly } from "../components/Responsive"

export default function Home() {
  return (
    <Layout title="" description="Generative visuals for everyone">
      <Head>
        <link rel="preload" as="image" href="/img/hero.jpg" />
      </Head>
      <main>
        {/*  */}
        <Hero />
        {/*  */}
        <Spacer height="5rem" />
        <CenterText>
          <SectionTitle fontSize="2.5rem" mobileFontSize="1.7rem">
            Beginner friendly
          </SectionTitle>
        </CenterText>
        <DesktopOnly>
          <CenterText className={style.wideText}>
            Intuitive workflow, easy to learn
          </CenterText>
        </DesktopOnly>
        <Spacer height="2.4rem" />
        <CenterH>
          <Timeline />
        </CenterH>
        {/*  */}
        <Spacer height="5rem" />
        <CenterText>
          <SectionTitle fontSize="2.5rem" mobileFontSize="1.7rem">
            Polished user experience
          </SectionTitle>
        </CenterText>
        <DesktopOnly>
          <CenterText className={style.wideText}>
            We spend (way too much) time on fixing all the small bugs, and
            making the experience as comfortable and intuitive as possible
          </CenterText>
        </DesktopOnly>
        <Spacer height="2.4rem" />
        <CenterH>
          <HoverImage
            src="img/demo.webp"
            className={style.wideImage}
            accentColor={BRAND.peach}
            noSmall
          />
        </CenterH>
        {/*  */}
        <Spacer height="5rem" />
        <CenterText>
          <SectionTitle fontSize="2.5rem" mobileFontSize="1.7rem">
            Tons of effects
          </SectionTitle>
        </CenterText>
        <DesktopOnly>
          <CenterText className={style.wideText}>
            High-level presets or low-level tools, for you to combine
          </CenterText>
        </DesktopOnly>
        <Spacer height="2.4rem" />
        <CenterH>
          <ImageGrid
            style={{
              borderRadius: "var(--radius-mid)",
            }}
            className={style.wideImage}
          />
        </CenterH>
        {/*  */}
        <Spacer height="5rem" />{" "}
        <CenterText>
          <SectionTitle fontSize="2.5rem" mobileFontSize="1.7rem">
            Create stunning animations
          </SectionTitle>
        </CenterText>
        <Spacer height="2.4rem"></Spacer>
        <CenterH>
          <div
            style={{
              borderRadius: "var(--radius-mid)",
              overflow: "hidden",
              border: "1px solid transparent",
              "--card-brand-rgb": BRAND_RGB.purple,
            }}
            className={`${style.wideImage} ${style.brandHoverBorder} coollab-card-fancy`}
          >
            <YoutubeVideo /* Trailer */ id="jsjkjCQCPno" />
          </div>
        </CenterH>
        {/*  */}
        <Spacer height="5rem" />
        <CenterText>
          <SectionTitle fontSize="2.5rem" mobileFontSize="1.7rem">
            Or live visuals
          </SectionTitle>
        </CenterText>
        <DesktopOnly>
          <CenterText className={style.wideText}>
            VJ, interactive installations, <i>etc.</i>
          </CenterText>
        </DesktopOnly>
        <Spacer height="2.4rem" />
        <LiveVisualsCards />
        {/*  */}
        <Spacer height="5rem" />
        <CenterText>
          <SectionTitle fontSize="2.5rem" mobileFontSize="1.7rem">
            Free and open-source
          </SectionTitle>
        </CenterText>
        <DesktopOnly>
          <CenterText className={style.wideTextSmaller}>
            You own the software, forever
          </CenterText>
        </DesktopOnly>
        <Spacer height="2.4rem" />
        <CenterH>
          <HoverImage
            src="img/team.jpg"
            className={style.wideImageSmaller}
            accentColor={BRAND.blue}
            noSmall
          />
        </CenterH>
        <DesktopOnly>
          <CenterText className={style.wideTextSmaller}>
            <i style={{ fontSize: "12px" }}>
              NB: No, the core team isn't that big. There is only one
              "full-time" developer, the others did punctual missions that
              lasted a couple of months
            </i>
          </CenterText>
        </DesktopOnly>
        {/*  */}
        <Spacer height="5rem" />
        <CenterText>
          <SectionTitle fontSize="2.5rem" mobileFontSize="1.7rem">
            Customizable
          </SectionTitle>
        </CenterText>
        <CenterText className={style.wideText}>
          Create your own GLSL nodes in a few lines of code!
          <DesktopOnly>
            <LinkInternal to="/Tutorials/Writing%20Nodes/Intro">
              {" "}
              Follow the tutorial
            </LinkInternal>
          </DesktopOnly>
        </CenterText>
        <Spacer height="2.4rem" />
        <CenterH>
          <HoverImage
            src="img/custom-nodes.webp"
            className={style.wideImage}
            accentColor={BRAND.peach}
            noSmall
          />
        </CenterH>
        {/*  */}
        <Spacer height="5rem" />
        <CenterText>
          <SectionTitle fontSize="2.5rem" mobileFontSize="1.7rem">
            Follow us
          </SectionTitle>
        </CenterText>
        <Spacer height="2.4rem" />
        <SocialsBigButtons />
        {/*  */}
        <Spacer height="5rem" />
        <CenterH>
          <div
            style={{
              borderRadius: "var(--radius-mid)",
              overflow: "hidden",
              border: "1px solid transparent",
              "--card-brand-rgb": BRAND_RGB.purple,
            }}
            className={`${style.wideImage} ${style.brandHoverBorder} coollab-card-fancy`}
          >
            <YoutubeVideo /* What is Coollab? */ id="nkKj_MTBBRI" />
          </div>
        </CenterH>
        <Spacer height="2.4rem" />
      </main>
    </Layout>
  )
}
