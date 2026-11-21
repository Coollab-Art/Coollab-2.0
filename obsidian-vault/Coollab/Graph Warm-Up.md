Running a graph's work before its first frame, so that frame doesn't stall. Since `219-Cache Store.md` instantiation runs every op whose inputs are constants (`Operation::is_warmable`) into the shared store, on the worker that instantiates. What is left open:

- Ops that depend on the render size are not warmed: the first frame at a size still renders them. The app knows its preview size; instantiating with it would warm them too, at the cost of wasted work when the size changes before the first frame.
- A [[Image Switcher (Launchpad Node)]] scene change still runs the scene's size-dependent ops on its first frame. Warming every scene's at the preview size is the same question.
- [[Perform Mode]] wants everything warm on entry, size-dependent ops included, which the item above would give.
- A switcher could pre-warm the scene it may pick next beyond its constant ops: shader compilation, opened videos, loaded files, and a first step with its readbacks landed, then held at frame 0 (prepared, not advanced: switched-to fireworks must not have exploded already). So a switch mid-show starts playing at once. It is for what cannot start instantly, not for readbacks: a readback with nothing landed yet outputs an explicit "none yet" that its readers handle (particle plan, 2026-11-21), so a particle scene renders from frame 0 without it. Which scenes to keep warm (the next one? every one of the switcher's?) is open, against their GPU memory. Related: [[Preload]].

Related: [[Runtime]], [[Live Coding]], [[Feedback]].
