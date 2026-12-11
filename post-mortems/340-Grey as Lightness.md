# Grey as Lightness

*2026 December 9*

Making patterns greyscale (step 3 of the library review) made the reading between a number and a colour matter everywhere: a Checkerboard, a gradient or a noise is a `Percentage` shown as a grey, and a colour image wired into a greyscale input (Edges) is read as a number. Both directions were linear light, a number the grey of that linear level and a colour read by its Rec. 709 luminance Y, with a `TODO(Color)` left by the colour spaces work (`335-Colour Spaces.md`).

## Alternatives considered

**Oklab lightness, vs linear light.** In linear light a ramp of numbers from 0 to 1 looks mostly white, its dark half squeezed into the first few percent, and 0.5 a light grey. A number `p` is now the Oklab colour `(L = p, 0, 0)`, converted into the reader's space by the colour spaces' conversions, and a colour read as a number gives its Oklab L (`SubtypeReading::Grey`, `ColorToNumber::Lightness`). A greyscale ramp then looks evenly spaced, and 0.5 a grey halfway to the eye.

**Both directions switched together, vs only the colour-to-number reading the user first asked for.** Lightness one way and linear light the other would brighten an image read as greys and shown again: a colour -> grey -> colour round trip has to give the grey back. So the two moved in one change, round trip tested on the CPU and the GPU (`a_grey_is_its_oklab_lightness_both_ways`).

**Lightness replacing Luminance, vs kept beside it as a wire option.** The plan proposed keeping Rec. 709 luminance as an option on the wire. The user wanted no choice between two perceptual readings: `Luminance` is gone from `ColorToNumber`, `Average` stays (an existing option, not part of this decision). `REC_709_LUMINANCE_WEIGHTS` and `luminance_wgsl` stay for their other readers, which want brightness rather than a reading of the wire: `HirImagePixels`' `KEEP_BY_BRIGHTNESS` and the particles'.

**The grey built in Oklab inside the value conversion, vs reading the source as an Oklab texel.** The first GPU version declared the grey's source encoding Oklab, so the texel conversion would take it to the reader's space. Wrong: the value conversion step runs in linear light, after the encoding step, so the Oklab triple was treated as linear RGB. The grey is now made where the value conversion makes it, `texel_from_oklab(vec4(level, 0, 0, 1))` (~~`texel_conversion.wgsl`~~ the code a conversion composes, `grey_wgsl`, since step 11b11: `349-One Conversion Plan.md`), its source staying linear.

**Every reference where a number becomes a colour regenerated, vs kept.** A number shown as a colour is darker in its lower half (`remapped_level`'s sRGB 170 became 72), so those references moved, each reported. No mechanism kept the old images (`guidelines/GENERAL.md`, Testing).
