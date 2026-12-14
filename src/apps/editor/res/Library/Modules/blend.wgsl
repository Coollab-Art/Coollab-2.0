// After W3C's "Compositing and Blending Level 1" (https://www.w3.org/TR/compositing-1/).
// Blend modes, as it defines them, on colours premultiplied in linear sRGB: what the blends of
// colours share. A mode's `B(Cb, Cs)` takes the colour below (the backdrop, `Cb`) and
// the one over it (the source, `Cs`), each unpremultiplied; `composited` lays the result source-over.
// TODO(Layers) A layer scene blending two passes lowers Normal and Add to a pipeline blend state
// instead of a shader reading both.

/// Lays `blended`, the mode's colour where `over` and `under` are both opaque, source-over: where
/// either is transparent, the other shows through. `opacity` goes from `under` alone (0) to the
/// result (1).
fn composited(over: vec4f, under: vec4f, blended: vec3f, opacity: f32) -> vec4f {
    let rgb = over.rgb * (1.0 - under.a) + under.rgb * (1.0 - over.a) + over.a * under.a * blended;
    let laid = vec4f(rgb, over.a + under.a * (1.0 - over.a));
    return mix(under, laid, opacity);
}

/// `color`'s own colour, not multiplied by its alpha: black where it is transparent.
fn unpremultiplied(color: vec4f) -> vec3f {
    if color.a <= 0.0 {
        return vec3f(0.0);
    }
    return color.rgb / color.a;
}

/// How bright `color` looks, in linear sRGB.
fn luminance_of(color: vec3f) -> f32 {
    return dot(color, vec3f(0.2126, 0.7152, 0.0722));
}

/// `color` shifted to the luminance `wanted`, its hue and saturation kept, brought back between 0
/// and 1 where the shift took a channel out (`SetLum` and `ClipColor`).
fn with_luminance(color: vec3f, wanted: f32) -> vec3f {
    let shifted = color + (wanted - luminance_of(color));
    let kept = luminance_of(shifted);
    let lowest = min(shifted.r, min(shifted.g, shifted.b));
    let highest = max(shifted.r, max(shifted.g, shifted.b));
    var clipped = shifted;
    if lowest < 0.0 {
        clipped = kept + (clipped - kept) * kept / (kept - lowest);
    }
    if highest > 1.0 {
        clipped = kept + (clipped - kept) * (1.0 - kept) / (highest - kept);
    }
    return clipped;
}

/// How far apart `color`'s highest and lowest channels are (`Sat`).
fn saturation_of(color: vec3f) -> f32 {
    return max(color.r, max(color.g, color.b)) - min(color.r, min(color.g, color.b));
}

/// `color` given the saturation `wanted`, its hue kept (`SetSat`): its lowest channel 0, its
/// highest `wanted`, the middle one between them as it was.
fn with_saturation(color: vec3f, wanted: f32) -> vec3f {
    let lowest = min(color.r, min(color.g, color.b));
    let spread = saturation_of(color);
    if spread <= 0.0 {
        return vec3f(0.0);
    }
    return (color - lowest) * wanted / spread;
}
