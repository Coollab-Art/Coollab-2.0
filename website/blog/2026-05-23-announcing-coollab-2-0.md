---
title: Coollab 2.0 🥳
description: A complete rewrite with many exciting new features!
slug: announcing-coollab-2-0
authors: [jules]
tags: [coollab-2-0]
image: /img/blog/coollab-2-announcement/outputs.jpg
hide_table_of_contents: false
---

import TextBlock from "@site/src/components/TextBlock"
import Spacer from "@site/src/components/Spacer"
import { BRAND } from "@site/src/components/brandColor"

For the past <b style={{color: BRAND.peach}}>7 months</b> I have been preparing this completely redesigned and improved version of Coollab. The goal is to the remove the limitations of the previous codebase to enable many new features that I (and maybe you!) have been wanting for years! This will make Coollab a much more <b style={{color: BRAND.peach}}>versatile</b> software than it is today!

<!-- truncate -->

<Spacer height="2rem"/>

<TextBlock imgSrc="/img/blog/coollab-2-announcement/vjing.jpg" large featured accentColor={BRAND.purple}>

## Proper VJ setup

Inspired by Resolume, you will finally have a dedicated UI to put all your scenes and switch between them:

- 1 graph of nodes (like in 1.0) = 1 scene
- Create many scenes
- Switch between scenes, easy and performant!
- Many transition effects
- (Also we will improve mapping a MIDI controller)
- (Also there will be many new ways of creating scenes, see the next section)

</TextBlock>

<Spacer height="3rem"/>

<TextBlock imgSrc="/img/blog/coollab-2-announcement/effects.jpg" large featured alignRight accentColor={BRAND.blue}>

<span className="move-title-anchor-to-the-left">

## Groundwork for new effects
</span>

The internal engine has been redesigned to be much more generic, opening the door to whole new categories of effects beyond what was possible with the shader-only approach of 1.0:

- 3D meshes, point clouds, gaussian splats
- Fluid simulations
- An improved particle system
- Text
- A proper feedback node
- Generative AI (StreamDiffusion, MediaPipe, *etc.*)

You will not get all of these day one, but the infrastructure is here to add them easily over time!

</TextBlock>

<Spacer height="3rem"/>

<TextBlock imgSrc="/img/blog/coollab-2-announcement/outputs.jpg" large featured accentColor={BRAND.peach}>

## More outputs

- You can now have multiple output windows, showing the same or different scenes!
- Videomapping features: 4-point perspective mapping and masks
- Dome and 360° projections
- LED installations
- Run your project in a webpage
- Export your visuals to OBS, Unity, Unreal, Godot, *etc.*
- NDI, Syphon (and Spout like before)

</TextBlock>

## What's next

TODO image wip de la 2.0 ? Ou alors la vidéo rigolote "Coollab a crash!!!"

Coollab 2.0 is not quite ready to be released yet, but we will be working hard on it <b style={{color: BRAND.peach}}>this summer</b> to bring you a beta version by the end of the summer, or the end of the year worst-case.
If you want to get it right now in <b style={{color: BRAND.peach}}>early access</b> (and support the project!) you can become a member on [Patreon](aez) or donate to the [crowdfunding campaign](aze) (TODO decide how the crowdfunding will work, and put the links there).

This campaign is very important to me as it will help shape the future of the project, and I would love it if this could become something sustainable. But at the very least this campaign will help me pay Benoît, my lovely intern who will be helping me with communication and community management this summer.

TODO photo benoit

Anyways, if you can't afford to donate to the project don't worry, Coollab 2.0 will be released <b style={{color: BRAND.peach}}>free and open-source</b> as soon as it is ready. _**And you have other ways of helping!**_ like [spreading the word](/Contribute/Outreach)!

TODO wishlist on steam

TODO follow us on social networks to stay updated