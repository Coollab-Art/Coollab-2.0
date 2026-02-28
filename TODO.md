- improve Variable system: add Desc, make it so when changing value in Blackboard we don't need to also re-set metadata and version. internal_variables should not use the Variable type since it doesn't need metadata. Move Variable package back to runtime? 
- hot reloading of images (make a note for later to disable in Perform mode? but some funny setups might depend on that (e.g. another system modifies the image on disk and the user expects it to reload) Its probably fine to always be hot-reloading (but keep a note of that design decision))
- for switcher node we should have a RtnSubRuntimeGraph node. Maybe then we remove the RuntimeGraph class completely and move all the code to the node? This avoids duplication. And by default instead of storing a RuntimeGraph for each Output, either we store a `dyn RuntimeNode`, or we hardcode the fact that it's always a `RtnSubRuntimeGraph`
- make debug print also show in console
- debug option to print whenever we rerender
- Setup a nice DebugOption system? But needs UI

