A resolution scale for the [[Preview]] alone: the whole scene rendered at a fraction of the preview's size while editing, upscaled into it - not saved in the project, never touching an export or the [[Coollab Player]]. See also [[Performance]], [[Editor]].

- The user is unconvinced it is needed: a UiNode's resolution scale (saved, in the Inspector), and the scene's own planned beside it, already trade the image for speed, and an export renders what the project says.
- What it would add: a heavy scene stays interactive on a weak GPU without editing the project, so a teammate on a stronger machine is not left with a blurry scene.
- Open: a setting of the editor (per machine), or a toggle of the Preview tab? Shown on the preview while on, so nobody judges a blurry image as the scene's look?
- Open: does it multiply the scene's saved scale, or replace it?
