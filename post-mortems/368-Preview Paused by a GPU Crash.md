# Preview Paused by a GPU Crash

*2026 December 14*

A user set a too large value on Boids, and reopening their project made the machine nearly unusable for minutes (feedback 2026-12-12-fdbc76c9). Read in the code, not reproduced: a huge `radius` puts every particle within reach of every other, so the neighbour pass is O(N²) and one dispatch takes seconds; the OS resets the GPU, the editor recreates the device, drops the simulation and compiles the same graph again, which runs the same dispatch again - with no limit, at every launch. The preview now pauses on a device loss, the project reopened included, until the user resumes it (`EditorState::preview_gpu_crash`, `ProjectView::preview_crashed_the_gpu`, `preview.resume_after_gpu_crash`).

## Alternatives considered

**Pause the preview, vs cap Boids' radius.** A cap fixes Boids only: any scene heavy enough loses the device the same way and loops the same way. Nor would a clamp of the grid's cell size help: the pairs within reach stay all of them, and capping the reach itself changes what the rule computes. A radius cap could still come on top, as a domain (past the scene's size it is useless), but was left out.

**Remembered across a relaunch, vs for the session.** The reporter's machine froze again each time Coollab opened the project: a pause forgotten at quit would crash it at the next launch, before the user could lighten the scene. It lives in the project's per-machine view, never the document: a teammate on a stronger GPU must not find the preview paused.

**Resumed only by the user, vs by the next edit.** An edit unrelated to the cost (a colour, a node moved elsewhere) would crash the GPU again. The user resumes explicitly, once they lightened the scene: ~~the status's "Resume the preview" link, over the preview and in the errors window,~~ the "Resume the preview" button in place of the preview's image (below), the status's link in the errors window, or `preview.resume_after_gpu_crash`. The graph still compiles while paused, so resuming renders at once.

**A centred hint in place of the image, vs the status in the preview's corner over it.** The other statuses sit in the corner, over the image, so the last good frame stays visible while a broken edit is fixed. A paused preview has no frame worth keeping: the crash is what it shows, centred with a big command button, as an unwired Output node's hint is. The status stays in the errors window, with its link.

**"Crashed", vs "lost" or "stopped responding", for the user.** A device is lost to a timeout's reset, a driver crash or its memory, and we cannot tell which: "the GPU crashed while rendering this scene" is the one word every user understands, and close enough for all three. "Stopped responding" fits the timeout better but says less. The runtime keeps "device loss", the event it reports; the editor's pause, which the user sees, says crash.

**`fault.gpu_device_lost` pretends this loss, vs a poll failure.** It pretended a failed device poll, a status no code reacted to. It now pretends a loss at the preview's render, so the debug option exercises the pause the user would hit.
