Running a graph's work before its first frame, so that frame doesn't stall. Since `219-Cache Store.md` instantiation runs every op whose inputs are constants (`Operation::is_warmable`) into the shared store, on the worker that instantiates. What is left open:

- Ops that depend on the render size are not warmed: the first frame at a size still renders them. The app knows its preview size; instantiating with it would warm them too, at the cost of wasted work when the size changes before the first frame.
- A [[Image Switcher (Launchpad Node)]] scene change still runs the scene's size-dependent ops on its first frame. Warming every scene's at the preview size is the same question.
- [[Perform Mode]] wants everything warm on entry, size-dependent ops included, which the item above would give.

Related: [[Runtime]], [[Live Coding]], [[Feedback]].
