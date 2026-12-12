[[Runtime]]

- TODO it should keep counting when time is paused (paused, the preview's clock gives the same frame, so the frame index holds: the frame index and the time are parts of the driver's `Clock`, `250-Clock Roles.md`, `354-Preview Playback.md`)
- TODO how do we keep the frame index in sync with time? e.g. if users go back in time? Maybe we cheat and compute it as time / 0.016. Or we accept that frame_index is supposed to just be an "id" to differentiate each frame, and that it never resets when the time resets. Time-based shouldn't use frame_index anyways. I wonder what the use cases are for frame_index
