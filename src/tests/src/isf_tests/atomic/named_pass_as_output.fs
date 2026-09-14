/*{
    "DESCRIPTION": "Pins OUR policy for the degenerate single-named-pass case: the only pass targets a fixed-size buffer (10x15), so it renders at that size, becomes the graph output, and the output boundary fits it into the requested render size - letterboxed, since 10x15 is portrait and the render is landscape. NOT an ISF-fidelity test: the reference implementations disagree here (desktop VVISF renders into the output buffer with a 10x15 viewport, leaving a corner; the JS port stretches the buffer over the whole canvas), so this reference is evidence of our own boundary behaviour only - see `132-Texture Sampling and VVISF Parity.md`. Real shaders should use a named pass plus an output pass instead, as in fixed_render_size_pixel.fs.",
    "ISFVSN": "2.0",
    "PASSES": [
        {
            "TARGET": "small",
            "WIDTH": "10",
            "HEIGHT": "15"
        }
    ]
}*/

// A gradient rather than an image, so the reference pins the geometry directly:
// the opaque region is the 64x96 Fit rect (10:15 in a 128x96 frame), centered
// horizontally, and the ramp across it is smooth rather than stepped in 10
// columns - i.e. the boundary upscale filters linearly, it doesn't point-sample.
void main() { gl_FragColor = vec4(isf_FragNormCoord, 0., 1.); }
