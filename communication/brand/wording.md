# Coollab — wording

All the reusable wording we copy-paste all the time. Reuse verbatim. When something doesn't quite fit, adapt rather than inventing a new description - and if the new phrasing is better, update it here so everything stays in sync. English only.
Remove the markdown syntax on platform that don't support it.

- [Descriptions](#descriptions)
  - [Tagline](#tagline)
  - [Core](#core)
  - [Extra](#extra)
  - [Profile bio for social media](#profile-bio-for-social-media)
- [Standard call-to-actions](#standard-call-to-actions)
  - [Try it](#try-it)
  - [Blog / news post](#blog--news-post)
  - [Community / help / behind-the-scenes](#community--help--behind-the-scenes)
  - [Crowdfunding phase](#crowdfunding-phase)
- [Hashtags](#hashtags)
  - [Core (always-on base)](#core-always-on-base)
  - [General / showcase](#general--showcase)
  - [VJ / live performance](#vj--live-performance)
  - [Dev / tech / open-source](#dev--tech--open-source)
- [Where this wording is copied](#where-this-wording-is-copied)


## Descriptions

Use the **Core** description everywhere; add one or more **Extra** paragraphs where there's room for a longer pitch.

Direction: **generative-visuals + beginner-friendly**. 

### Tagline

```
✨ _**Generative visuals for everyone**_ ✨
```

### Core

```
Coollab is a free, open-source, node-based software for creating generative visuals in real time. It is designed to be very intuitive and easy to use, yet very powerful and flexible!
```

### Extra

```
Start with any image or shape, like your Webcam, add any modifier on top of it, like a Kaleidoscope, and you already have some cool results. You can then play with the 100s of effects to change the color, distort the image, add particles, react to audio, and much more!
```

```
Coollab can be used for VJing, exporting videos, creating interactive installations, *etc.*!
```

```
[Here are some tutorials to help you get started](https://coollab-art.com/Tutorials/Getting%20Started/Intro)
```

```
Coollab is a beginner-friendly alternative to TouchDesigner.
```

### Profile bio for social media

```
✨ Generative visuals for everyone ✨
Easy to use • Free & Open Source
Nodes • Shaders • Particles
VJing • Interactive Installations
Windows • Linux • MacOS
🔗 https://coollab-art.com/
```

Crop if the platform doesn't allow that long of a description.
Remove the link if the platform has a dedicated website link field.

## Standard call-to-actions

**Default to "Try it".** One CTA per post. Swap the default only when the post has a more natural next step.

### Try it
```
Download for free at https://coollab-art.com/
```

### Blog / news post
```
Read the full post: (the post's link)
```

### Community / help / behind-the-scenes
```
Come chat with us on Discord - https://discord.com/invite/QEjqnEy4aT
```

### Crowdfunding phase

TODO(Crowdfunding) determine what the actual crowdfunding platform will be, and fill in the Steam URL once the page exists.

**Not yet active - this becomes the default CTA once the crowdfunding phase starts.** From then on, *every* teaser / new-feature post ends on early access, not on the plain download:

```
Try it now in early access - https://www.patreon.com/c/Coollab
```

```
Wishlist Coollab on Steam - (Steam page URL)
```

- **The build must exist before the post goes out.** Every teaser has to be immediately testable - build and publish the new beta *first*, then post. A post about a feature nobody can touch yet burns the early-access pitch.
- **Steam is free, and we still ask for wishlists.** Wishlists are what makes Steam surface us in its own discovery pages, so they buy visibility we can't buy otherwise. (Worth checking how Steam handles wishlists for free titles before we lean on it too hard - the mechanics differ from paid games.)
- Pick whichever of the two CTAs fits the post; one CTA per post, as above.

## Hashtags

**Guidelines:**
- **Core is the always-on base** - include it whenever you have room, then add the topic set(s) (Showcase / VJ / Dev) that fits the post.
- When the post shows an artwork (made by us or a community member), add `#madewithcoollab`; encourage users to tag their own Coollab creations with it so we can find and reshare their work.
- **Trim to fit each platform** - Instagram tolerates many (Core + a full topic set); Mastodon, Bluesky, Twitter, and LinkedIn prefer just a handful (1-3). When slots are tight, keep the topic tags (most discovery value); `#coollab` has little discovery value, so it's the first to drop. Keep `#madewithcoollab` on artwork shares - it's how the community pool gets built.
- Mastodon: capitalize multi-word tags for screen-reader accessibility (e.g. `#GenerativeArt`, `#CreativeCoding`).

### Core (always-on base)

`#coollab #generativeart #creativecoding`

### General / showcase

`#proceduralart #realtime #visualart #abstractart`

### VJ / live performance

`#vjing #vj #livevisuals #liveperformance #visualsdj #audioreactive #projectionmapping`

### Dev / tech / open-source

`#opensource #glsl #shaders #nodebased #graphicsprogramming`

## Where this wording is copied

When a description or the tagline changes here, update its living copies too. Deliverables are snapshots of their day and stay as they are.

- **Tagline**: `README.md`, `website/docusaurus.config.js` (`tagline`), `website/src/components/Hero.js`, `website/src/pages/index.js` (page `description`), and in the Linux packages: `src/apps/editor/app-resources/com.coollab_art.Coollab.desktop` (`Comment=`) and `com.coollab_art.Coollab.metainfo.xml` (`<summary>`).
- **Core + Extra descriptions**: `README.md`, and `<description>` in `src/apps/editor/app-resources/com.coollab_art.Coollab.metainfo.xml`. That one is what Linux software stores show, and Flathub once Coollab is listed there.
- **Profile bio**: on each platform's own profile, which grep can't find - update them by hand.
