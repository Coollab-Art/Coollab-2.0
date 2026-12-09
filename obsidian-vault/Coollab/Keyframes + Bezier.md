Good review of expected shortcuts / controls: https://youtu.be/HPIt6ICjzGM?t=291
Apparently people really like snapping to frames: https://discord.com/channels/823853172619083816/1422563314902499378
Maybe we can add an arbitrary (and customizable) time interval, like 1/60 seconds, and snap keyframes to that (and allow to disable snapping, which should probably be disabled by default?)
[Mo's review](https://youtu.be/gNCgKrY5sKY?t=620) (and follow up discussion in [TiXL Discord](https://discord.com/channels/823853172619083816/1422563314902499378))

Interesting discussions in TiXL Discord:
- https://discord.com/channels/823853172619083816/1439627750640975942

## Bezier curves to describe functions (not only for keyframes)

Check out https://github.com/gboisse/splines-lib

See [Bezier Rgb Curves](https://github.com/CoolLibs/Cool/blob/main/src/Cool/RgbCurve/_README.md): https://www.youtube.com/embed/N03GNPn64kw
And how do we send these curves to the shader ? Do we bake it into a texture ?

### The quest for Bezier Curves representing 1D->1D functions

Observations:
- The case of Quadratic Bezier is trivial: just make sure the handle's x is between the two control points' x.
- We want to make sure that `Bezier(t).x` is strictly increasing when `t` increases, meaning it's derivative has to be positive at all time.

I implemented a solution that works very nicely: https://github.com/JulesFouchy/Bezier-Function-Editor
Observation: no need to constrain the curve to make sure it's a proper function, it happens anyways and clamps very nicely with the way the code samples the curve as a function.
- The keyframe editor's view spans the keys and their handles in values, and the keys in positions until panned (`inspector/keyframe_editor.rs`): a curve leaving that range between two keys (a Bezier overshoot, a folded segment) is cut. Sample the plot's extent from the render, or let the user zoom the values too?
- The preview's plot (`HirPlot`) shows a default view, 0 to 1 by -1.2 to 1.2 (`PlotView::default`, a `TODO(Editor)` in `render_preview`): a Keyframes whose keys span other values is drawn off it, until the preview pans and zooms like the editor.
- **Path**: a Keyframes of `Position2D` / `Position3D` keys, a keyframed path (`Number -> Position`), deferred at step 4d until a reader wants one. `coollab::keyframe_table` and `builtin::mix` already work for any `Interpolable` `T` (`builtin::mix` written for the encoding its importer computes); what is missing is the Brick, its handles (a vector `T` has none yet: Bezier is for a scalar `T` only) and a widget drawing the path. Not to be named Curve, kept for a `Percentage -> Position`.
