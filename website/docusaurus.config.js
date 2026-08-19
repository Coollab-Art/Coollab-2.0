// @ts-check

import { themes as prismThemes } from "prism-react-renderer"
import remarkMath from "remark-math"
import rehypeKatex from "rehype-katex"

const organizationName = "Coollab-Art"
const projectName = "Lab"

/** @type {import('@docusaurus/types').Config} */
const config = {
  title: "Coollab",
  tagline: "Generative visuals for everyone",
  favicon: "img/favicon.ico",
  url: `https://coollab-art.com/`,
  baseUrl: `/`,

  // GitHub pages deployment config.
  // If you aren't using GitHub pages, you don't need these.
  organizationName, // Usually your GitHub org/user name.
  projectName, // Usually your repo name.
  trailingSlash: false,

  onBrokenLinks: "throw",
  markdown: {
    hooks: {
      onBrokenMarkdownLinks: "throw",
    },
  },

  // Even if you don't use internalization, you can use this field to set useful
  // metadata like html lang. For example, if your site is Chinese, you may want
  // to replace "en" with "zh-Hans".
  i18n: {
    defaultLocale: "en",
    locales: ["en"],
  },
  presets: [
    [
      "classic",
      /** @type {import('@docusaurus/preset-classic').Options} */
      ({
        docs: {
          path: "content",
          routeBasePath: "/",
          sidebarPath: "./sidebars.js",
          remarkPlugins: [remarkMath],
          rehypePlugins: [rehypeKatex],
        },
        theme: {
          customCss: ["./src/css/custom.css", "./src/css/icomoon.css"],
        },
        blog: {
          showReadingTime: true,
          // We don't use truncation markers - the blog cards show the
          // `description` frontmatter, not a post excerpt.
          onUntruncatedBlogPosts: "ignore",
          feedOptions: {
            type: "all",
            title: "Coollab Blog",
            description: "News and updates from Coollab",
            copyright: `Copyright © ${new Date().getFullYear()} Coollab`,
          },
        },
      }),
    ],
  ],
  plugins: ["./src/plugins/example-projects-plugin.js"],
  stylesheets: [
    {
      href: "https://cdn.jsdelivr.net/npm/katex@0.13.24/dist/katex.min.css",
      type: "text/css",
      integrity:
        "sha384-odtC+0UGzzFL/6PNoE8rX/SPcQDXBJ+uRepguP4QkPCm2LBxH3FA3y+fKSiJ+AmM",
      crossorigin: "anonymous",
    },
    {
      href: "https://maxcdn.bootstrapcdn.com/font-awesome/4.7.0/css/font-awesome.min.css",
      type: "text/css",
      integrity:
        "sha384-wvfXpqpZZVQGK6TAh5PVlGOfQNHSoD2xbE+QkPxCAFlNEevoEH3Sl0sibVcOQVnN",
      crossorigin: "anonymous",
    },
    {
      href: "https://fonts.googleapis.com/css2?family=League+Spartan:wght@400;700&family=Roboto:wght@400;700&display=swap",
      type: "text/css",
    },
  ],

  themeConfig:
    /** @type {import('@docusaurus/preset-classic').ThemeConfig} */
    ({
      image: "img/page-hero.png",
      colorMode: {
        defaultMode: "dark",
        disableSwitch: true,
        respectPrefersColorScheme: false,
      },
      navbar: {
        hideOnScroll: false,
        title: "",
        logo: {
          alt: "Coollab Logo",
          src: "img/logo.webp",
        },
        items: [
          {
            type: "doc",
            docId: "Tutorials/Getting Started/Video Playlist",
            position: "left",
            label: "Tutorials",
          },
          {
            to: "/Examples",
            position: "left",
            label: "Examples",
            activeBaseRegex: "^/Examples(/|$)",
          },
          {
            to: "Gallery",
            position: "left",
            label: "Gallery",
          },
          {
            to: "Contribute",
            position: "left",
            label: "Contribute",
          },
          {
            to: "/blog",
            position: "left",
            label: "Blog",
          },
          {
            type: "custom-socials",
            position: "right",
          },
          {
            to: "/Download",
            position: "right",
            label: "Download",
          },
        ],
      },
      prism: {
        theme: prismThemes.github,
        darkTheme: prismThemes.dracula,
        additionalLanguages: ["glsl", "cmake"],
      },
    }),
}

export default config
