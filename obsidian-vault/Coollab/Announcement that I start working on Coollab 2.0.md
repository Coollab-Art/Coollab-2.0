Rust + Bevy + Tauri + Svelte

I'm slowly starting to design *"Coollab 2.0"*, a big new step for Coollab!

The goal is to add Scenes and a few ways to combine scenes to create a show / a video. This is going to be a HUGE improvement to the VJ workflow, as it is currently quite painfull to switch between effects that you have created (you have to use one big "Midi multiselect" node, which is laggy and ugly, and all the different effects are in the same graph which becomes quite cluttered). The plan is basically that current Coollab will become just one scene in Coollab 2.0, and Coollab 2.0 will have a Launchpad (like Resolume's media grid) for VJs to switch scenes easily, a timeline for scripted sequences of scenes, layers to overlay scenes on top of each other easily, and maybe even more innovative ways to use scenes! (crating a "blend mode" scene to define your custom blending operations that you can then reuse in any layer / when overlaying scene in the timeline or the launchpad, "post-process" scenes that you can easily reuse and apply on any other scene, etc., basically Node Groups but on steroid)

A first beta version will be available relatively soon! (Be open about the crowdfunding strategy ?)
- 1€ -> access to beta
- 5€ -> access to monthly meetup of news + your feedback
- More -> thank you!
I want to make it accessible to everyone (maybe sell on steam to make it easier to access??=)

- Scenes, with efficient transitions : Timeline, Launchpad, Layers!
- CPU evaluation (e.g. integrate MediaPipe for silhouette detection, StreamDiffusion for generative AI, etc.)
- Faster development and nicer UI, thanks to complete rewrite in modern technologies (Rust + Web!) Keeping everything lightweight thanks to Tauri
	- > Web for high-quality UI, Rust renderer for high performance
- Beautiful nodes menu, with preview and animated thumbnails
- Output configuration (multiple windows, mapping, 360, dome, LEDs)
- Run standalone without the editor UI, or export shader for Unity/Unreal/Godot, OBS, Shadertoy, Webpage, etc.
- Finally a proper feedback node!
- Particles on MacOS!
- Text!
- Laying the ground work for 3D Meshes, mesh and point cloud manipulation, gaussian splats, fluid simulations, improved particle system, generative AI (stream diffusion, etc.) and much more.
- Thanks to Bevy for handling text, meshes, etc !
- Improved performance!
- UTF-8 strings!
- More open-source collaboration thanks to a more accessible codebase (html / css for the ui, the backend is in Rust which is about as rough as C++, but at least it's more modern)