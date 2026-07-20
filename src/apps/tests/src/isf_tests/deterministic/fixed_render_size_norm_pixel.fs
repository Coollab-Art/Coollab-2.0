/*{
    "DESCRIPTION": "Must export an image at the requested resolution, not the fixed size set in PASSES (15x10)",
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "TYPE": "image",
            "NAME": "inputImage"
        }
    ],
    "PASSES": [
        {
            "WIDTH": "15",
            "HEIGHT": "10"
        }
    ]
}*/

vec4 deterministic_bilinear(sampler2D tex, vec2 normCoord, vec2 texSize) {
    vec2 unnorm = normCoord * texSize;
    vec2 unnorm_center = unnorm - 0.5;
    vec2 i = floor(unnorm_center);
    vec2 f = fract(unnorm_center);
    vec2 p00 = clamp(i + vec2(0.0, 0.0), vec2(0.0), texSize - 1.0);
    vec2 p10 = clamp(i + vec2(1.0, 0.0), vec2(0.0), texSize - 1.0);
    vec2 p01 = clamp(i + vec2(0.0, 1.0), vec2(0.0), texSize - 1.0);
    vec2 p11 = clamp(i + vec2(1.0, 1.0), vec2(0.0), texSize - 1.0);
    vec4 c00 = texture2D(tex, (p00 + 0.5) / texSize);
    vec4 c10 = texture2D(tex, (p10 + 0.5) / texSize);
    vec4 c01 = texture2D(tex, (p01 + 0.5) / texSize);
    vec4 c11 = texture2D(tex, (p11 + 0.5) / texSize);
    return mix(mix(c00, c10, f.x), mix(c01, c11, f.x), f.y);
}

void main() { 
    gl_FragColor = deterministic_bilinear(inputImage, isf_FragNormCoord, IMG_SIZE(inputImage)); 
}
