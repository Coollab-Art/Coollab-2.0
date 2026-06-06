---
tags:
  - Externalisable
  - Makes_users_happy
---

- Video frames are decoded and carried through the graph at the video's native resolution; the [[Runtime]] only downscales to the [[Render Size]] at the output boundary. Could be worthwhile to downscale the decoded frames *earlier* to avoid carrying oversized frame data - but only as a deliberate user choice, or a [[Compiler]] optimization confident it won't degrade visuals (e.g. final output much smaller than the source). See [[Reduce the render size of any runtime node]]. ([[Performance]])
