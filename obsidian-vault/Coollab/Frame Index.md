[[Runtime]]

- TODO we should update it whenever we render, even if time is paused. And we should not reset it when recreating the Runtime, just like Time is not reset
- TODO how do we keep frame_index in sync with time? e.g. if users go back in time? Having both variables in the blackboard is annoying because then users have to change both via OSC. Maybe we cheat with frame_index and compute it as time / 0.016. Or we accept that frame_index is supposed to just be an "id" to differentiate each frame, and that it never resets when the time resets. Time-based shouldn't use frame_index anyways. I wonder what the use cases are for frame_index
