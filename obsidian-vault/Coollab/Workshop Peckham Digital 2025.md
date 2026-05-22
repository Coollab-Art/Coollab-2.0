[Coollab](https://coollab-art.com/) is an emerging open source tool for VJs and generative artists. It is designed to be very simple and intuitive, with a node-based approach that is quite different from the ones you might (or might not) be used to. Create some intricate geometric or organic patterns, animate them over time, and add audio reactivity or hardware control to build live visuals or export videos. In this workshop you will learn the basics of creating scenes and effects with Coollab, preparing them for a VJ show, and making them react to music and / or a MIDI controller.
(Note: if you can bring a MIDI controller, please do. We will have one that we can share around, but the more we have the better)

### Workshop requirements
- Bring your laptop with [Coollab](https://coollab-art.com/) installed
### About Jules Fouchy

Jules Fouchy is a graphics programmer and amateur artist / VJ. They created Coollab 5 years ago and have been working on it in their spare time ever since. They worked at Spiders (a video game company) as a graphics engineer on their game engine, and are now working at Smode, a Media Server for concerts, shows and TV. They also occasionally teach programming and math at university.

##

(16 to 18 people, beginner friendly, cf l'agreement envoyé par mail, et la description que j'ai faite:
Coollab is an emerging tool for VJs and generative artists. It is designed to be very simple and intuitive, with a node-based approach that is quite different from the ones you might be used to. Create some intricate geometric or organic patterns, animate them over time, and add audio reactivity or hardware control to build live visuals or export videos.
In this workshop you will learn the basics of creating scenes and effects with Coollab, preparing them for a VJ show, and making them react to music and / or a MIDI controller.
(Note: if you can bring a MIDI controller, please do. We will have one that we can share around, but the more we have the better)
)

- Passer en thème clair, et scale l'UI un peu

Début workshop: tour de table, dites votre nom et ce que vous faites / ce que vous voulez apprendre du workshop. Dites un peu votre bakcground artist / dev, est-ce que vous avez déjà utilisé des logiciels similaires genre TouchDesigner. I'll start: "Hey I'm Jules, and I dev Coollab blabla"

## Déroulé

- 2D Transforms are the best
- Circular Inversion
- Applied to webcam
- That's basically step 1, you can already play with Coollab

- Step 2: control params with an image (step 1.5 is to control the params in the inspector)
- Disk
- Noise as Radius (explain what Noise is)

- Step 3: control params with Time (+ Sine Wave)
- Or Audio (Volume is simple yet already very powerful)
- Show Remap node
- Show Audio config
- Or use MIDI
- Show emulate midi keyboard

- Step 4: types of nodes
- Conversion Shape -> Image but not the other way around
- Show both Glow nodes, the one for Shape looks better, but doesn't work on images
- Curves
- Quickly: we have 3D and Particles


## Exercices

- Reproduire le tuto de la "Timeline" du site, trouver les bons params pour refaire le même effet, et jouer avec les params, faire des variations, changer la Shape de base, etc. Aussi l'animer, par ex bouger le centre de la chromabb along a curve
- Try make a vortex with the Rotate node and the right kind of greyscale pattern as the Angle (also the "wrong" patterns will also give cool results)
- Distort Webcam when you scream
  - Shaping function to detect only high volumes (or use high frequencies)
  - Use Glitch node and / or 2D distortions to create some kinds of stripes
- If you want to try some 3D, the Menger Fractal node is a bit finicky but can give very cool results. Play with input shape and params to create some cool fractal