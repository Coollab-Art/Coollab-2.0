Or we could even export to a whole [[RuntimeGraphDesc]] (all MIDI nodes become input variable, the multi-select node becomes a proper RtnSwitcher, the image node becomes a RtnLoadImage, etc. To know the v1 node type, we can just read the name and hardcode it, it's temporary code anyways)

- test if node detection by name still works when we rename an instance of the node
- make a quick pass on the glsl and strip unused functions
- properly blend to black if we have alpha in image
- test caching node

Maybe supplanted by a [[mod]] export ?