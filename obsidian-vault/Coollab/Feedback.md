
Take inspiration from TouchDesigner's feedback loop?

## Code

- The plan's "stabilize when frozen" caching doesn't actually fire - content_version is the render pass's input-hash (which includes the walking Read version), so it churns every frame even on frozen pixels. Not a regression (old ping-pong always re-rendered too). True content-derived versioning is a separate enhancement. - Content-derived `content_version` so frozen feedback actually caches. Today `FrameHistoryWrite` stores the render pass's *output version*, which is `DependsOn(hash(input versions))` - and one input is the `FrameHistoryRead` whose version walks the frame window, so it churns every frame and downstream re-renders forever (same as old ping-pong, so not a regression, just no caching win). To make a frozen producer stabilize, store a content-derived version instead: hash of the actual pixels, or a "producer didn't change" flag the render pass sets. Until then the `version()` comment's "stabilizes when frozen" is aspirational.

- make the Capacity a pin on the IrnFrameHistory ? (probably not, since we can't easily change that value at runtime ? or maybe we can ?)
## Implementation idea:

Add a new kink of "input" (called REQUIRES because it is not an INPUT because it will not show up as an input pin on the node):
```glsl
REQUIRES PingPongRenderTarget 'Render target;'
INPUT UV->Color 'Image';

Color main(UV uv)
{
  'Render target'.write(_original_uv) = 'Image'(uv); // Write the image of this frame. We use _original_uv because UV modifiers might have modified uvs, but we still want to write the texture at the actual pixel location.
  return 'Render target'.read(uv);             // and return the image that was written the previous frame
}
```
This PingPongRenderTarget will be generated automatically with the normal INPUT system, which makes this Feedback loop feature integrate in Coollab much more nicely than I thought ! No need to hard-wire too much special behaviour: just a new INPUT type! and the slightly different behaviour of REQUIRES (that we might reuse for other things later?)

**Problem:** what happens when the output of this node is used twice? This means we will write twice to the render target: it is either a loss of performance (but this is not a problem since this is the Coollab philosophy: every node that is used twice is evaluated twice) or, if the render is different between the two nodes that use our node, then only the last one will be written to the texture, and the first will not see the right image next frame. This can happen with UV modifiers: they will modify what `'Image'(uv)` returns. So we probably need to generate one PingPongRenderTarget per node that uses our node.

## Cool effects to do with it

https://github.com/orgs/CoolLibs/projects/1/assets/45451201/6e45d5b9-6fd3-4d83-9bca-9671e815ec0f

(Made by NΞWΞMKA on the Tooll3 discord server, in Share Your Stuff https://discord.com/channels/823853172619083816/823919825260249128/1216880515936817264)

Chaining several "delay" nodes to get the N last frames: https://discord.com/channels/846087110758891540/1472608672629784587 (or maybe we should just have a param on the node to say how many frames we want to save. Then it returns a list and we could do [[Image List Operation]]s like blending all of them together)