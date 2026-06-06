The requested render size is enforced by the [[Runtime]] at the output boundary (`Runtime::render` fits the graph output to render_size with Fit/letterbox), not by a node inside the graph. So any graph - hand-built or compiled - always outputs at the requested size, regardless of what its output node produces (image at native size, video, ISF pass with a custom WIDTH/HEIGHT).

- Optimization: this boundary fit is NOT node-cached, so a graph whose output size differs from render_size (ISF custom WIDTH/HEIGHT, video, load_image) does one extra GPU blit every frame even when nothing changed. Could cache it keyed on (output node version + render_size) so a static scene skips the reblit. Negligible today (the surface blit already runs every frame), but worth keeping in mind. ([[Performance]])

- See also [[Reduce the render size of any runtime node]] for the user-facing feature of lowering the render size of individual nodes to trade quality for speed.
