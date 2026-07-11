https://gmic.eu/ - a full-featured image-processing framework with 600+ filters (the [[Krita]] / GIMP "G'MIC-Qt" plugin).

- G'MIC is CPU-only (built on CImg, no real GPU backend), so it's a poor fit for direct integration into our realtime GPU pipeline - the per-frame GPU<->CPU readback/upload round-trip stalls rendering and doesn't compose between render passes.
- Licensing is not a blocker: `libgmic` core is CeCILL-C (LGPL-like) and embedding in non-GPL software is explicitly allowed. But embedding the engine is not the interesting path.
- Instead, treat G'MIC's catalog as an **inspiration source**: many of its best-loved effects (stylize, LIC / line-integral-convolution, painterly / edge / halftone filters) are portable to GLSL and would become realtime, composable shader nodes. Browse the filter list, pick high-value effects, reimplement as shaders.
- If a specific filter ever proves too complex to reimplement, revisit G'MIC only as an offline / non-realtime CPU node (via the planned [[Lua]] / [[Python]] CPU-node path), never in the live frame path.

See also [[Big lists of Similar Softwares]].
