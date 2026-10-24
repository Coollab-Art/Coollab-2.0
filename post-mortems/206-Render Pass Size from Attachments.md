# Render Pass Size from Attachments

*2026 October 24*

*Status: implemented.*

`DtnRenderPass` / `OpRenderPass` had a `render_size` pin (`100-Render Pass Output Size Pin.md`), and `DtnFullscreenPass` / `DtnMeshPass` one that only forwarded to it. Since attachments became nodes of their own, each built at the size its own `size` pin says, the pass resolved its `render_size` only to drop it, and every caller connected it to the same node as the attachments' size. All three pins are gone: a render pass's size is its attachments' size.

## Alternatives considered

**The attachments' size, vs. a size pin on the render pass.** The user's first question was whether a render pass should have its own size, independent of its inputs. It does: its attachments', which their own nodes set independently of the textures it samples, and which wgpu requires to agree. A second size on the pass could only repeat theirs or contradict them - and nothing read it, so a contradiction would have gone unnoticed. It also made the pass re-run when the render size changed, which the attachments' versions already do. The higher composites that really size their attachments with it (`DtnScene`, the deferred renderer, ISF passes) keep their render size.
