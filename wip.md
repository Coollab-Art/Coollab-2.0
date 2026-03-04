very interesting observation, make sure to note that
> We CAN keep the bufferless approach, but there's a subtle issue with the single-triangle trick: our 3 vertex positions are (-1,-1), (3,-1), (-1,3), so two vertices have UVs of (2,0) and (0,2) — outside [0,1]. The custom vertex shader computes varyings at these extreme positions, and they get interpolated through the clipped region. For nonlinear operations (like polar coordinate rotation), this produces slightly different interpolation than a proper quad where all corners are in [0,1].

- delete claude local settings from git repo
- note for later: the isf with many render passes exceed the number of bind groups. Maybe we should let naga analyze which textures are actually used in which pass and only bind those. This will save a lot