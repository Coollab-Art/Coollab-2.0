A preview slower than a frame on the GPU makes the whole editor lag, since the UI's draw shares the one GPU queue with it: reports 2026-12-10-f1369c77, 2026-12-10-cd97e663 and 2026-12-10-2c7c1af9 (Macs, previews of 90-190 ms per frame) froze the UI 0.3-0.8 s at a time. See also [[UI Performance]], [[Preview Resolution]], [[Performance]].

- What blocks: on Metal, `get_current_texture` waits (no timeout) until an older frame was shown, which waits behind the preview's GPU work; `queue.submit`/present in `paint` seem to wait too. `runtime::FramesInFlight` caps the queue at 2 preview frames, so the UI waits up to about twice a preview frame.
- The freeze detector now calls such a wait `FreezeCause::WaitBehindPreview` and only logs it: the UI still lags, nothing fixes it yet.
- In 2.0.0-alpha.4 the detector still reported them: its "is the preview animating" gate read a count older than 200 ms as a stopped preview, which a preview of 1 s per frame always is. 11 more reports from an M2 with 8 GB (2026-12-11 and 2026-12-14, VHS Glitch at 1309 ms, Film Grain at 113 ms) froze the UI 0.3-4.5 s, mostly in `acquire_surface`. The gate now waits for the frames the GPU may have queued.
- Ideas, to weigh in an `/ideal-design`:
	- Render a heavy preview at a lower rate than the UI: 1 frame in flight, and skip the preview's frame while its last one is not done, so the UI waits at most one preview frame. Still a full preview frame of lag when it is 600 ms?
	- Split a preview frame into tiles shorter than a display frame, submitted over several UI frames, so egui's draw slips in between. Costs: a tile boundary for every pass, feedback effects reading the previous frame whole?
	- A second queue (where the backend offers one, Metal does) so the UI never waits behind the preview: wgpu exposes one queue per device today?
	- Lower the preview's resolution automatically while it is slower than a frame (see [[Preview Resolution]]), and say so: the user picks quality back.
