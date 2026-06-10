This bug seems related to [[macOS]] and [[wgpu]].

**Steps to reproduce :**
1. Run the program (with MTL_HUD_ENABLED=1 for debug info)
2. Unfocus the window (switch to another desktop/focus on another window)
3. Wait for a minute or two
4. Focus the window again

This causes severe frame drops. The whole computer is affected by the slowdowns, not just the program (it can even reboot). The debug window shows that the memory usage skyrockets when focusing the window after leaving it for a while. 
The bug can also happen when resizing the window.

The issue is well documented online but does not seem to be resolved.

**Online issues describing the problem** :
- [Memory Peak on Resizing to Fullscreen / Switching Desktops (macOS)](https://github.com/gfx-rs/wgpu/issues/4779)
- [Possible fix ?](https://github.com/sotrh/learn-wgpu/issues/207#issuecomment-1235400560)

**Other issues that might be related** :
- [Metal backend: Steady memory leak (~1 MB/10s) from render pass creation](https://github.com/gfx-rs/wgpu/issues/8768)
- [Command encoder memory leak on Metal (and all backends) - cleanup never runs](https://github.com/gfx-rs/wgpu-native/issues/541)
