// Keep in sync with `communication/brand/links.md`
// The order here drives the order in the footer and the /links page
// (put the most important first). `navbar: true` also shows the link in the
// navbar (kept short).

export const LINKS = [
  {
    key: "discord",
    label: "Discord",
    url: "https://discord.com/invite/QEjqnEy4aT",
    navbar: true,
  },
  {
    key: "instagram",
    label: "Instagram",
    url: "https://www.instagram.com/coollab_art",
    navbar: true,
  },
  {
    key: "bluesky",
    label: "Bluesky",
    url: "https://bsky.app/profile/coollab.bsky.social",
    navbar: true,
  },
  {
    key: "mastodon",
    label: "Mastodon",
    url: "https://mastodon.social/@Coollab",
    navbar: true,
  },
  {
    key: "twitter",
    label: "Twitter",
    url: "https://x.com/coollab_art",
    navbar: true,
  },
  {
    key: "youtube",
    label: "YouTube",
    url: "https://www.youtube.com/@coollab_art",
    navbar: false,
  },
  {
    key: "patreon",
    label: "Patreon",
    url: "https://www.patreon.com/c/Coollab",
    navbar: false,
  },
  {
    key: "etsy",
    label: "Etsy (Merch)",
    url: "https://www.etsy.com/shop/CoollabArt",
    navbar: false,
  },
  {
    key: "linkedin",
    label: "LinkedIn",
    url: "https://www.linkedin.com/company/coollab-art",
    navbar: false,
  },
  {
    key: "github",
    label: "GitHub",
    url: "https://github.com/Coollab-Art/Coollab",
    navbar: false,
  },
  {
    key: "email",
    label: "E-Mail",
    url: "mailto:coollab.lib@gmail.com",
    navbar: false,
  },
]

export const NAVBAR_LINKS = LINKS.filter((link) => link.navbar)

export const linkFor = (key) => LINKS.find((link) => link.key === key).url
