# Output System

*2026 February 27*

## Multiple Outputs

Multiple outputs can be active simultaneously. They are **independent by default**:

- Each output references a scene to render and renders it at its own resolution
- Two outputs showing the same scene render independently - this is correct because different aspect ratios produce different compositions, and resolution-dependent shader effects would differ
- **No automatic sharing of runtime graph subgraphs between outputs.** The complexity is not worth it for such a rare use case (and different framerates across independent outputs would make sharing even more complicated). It's the user's responsibility to use suboutputs when they want to share work

## Suboutputs (a.k.a. "Mimic")

A suboutput is a lightweight output **attached to a parent output** that reuses the parent's rendered texture instead of triggering its own render.

**Adaptations a suboutput can apply:**
- Downscale / upscale
- Crop / fit (different aspect ratio)
- Color space conversion (each output/suboutput may target a different color space)

**Common use cases:**
- Editor preview panel reusing the projector output's image
- Same image on two windows (one main, one monitor)
- LED strip extracting one row of pixels from a rendered image

**Ownership model:** suboutputs are always attached to a specific parent output ("Output A has suboutputs B and C"), not a loose "Output B references Output A" graph. This keeps the model simple and hierarchical.

## Framerate

- Each output and suboutput can have a different framerate
- The parent output drives the rendering cadence
- Suboutputs grab the latest available frame from their parent whenever they need to update
- A suboutput running at a higher framerate than its parent will display stale frames between parent updates - the parent effectively caps the visual update rate
- Different framerates across independent outputs are another reason why sharing subgraphs would be complicated
