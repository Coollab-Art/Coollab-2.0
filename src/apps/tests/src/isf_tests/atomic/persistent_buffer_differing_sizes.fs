/*{
	"DESCRIPTION": "demonstrates the use of two-pass rendering- the first pass renders to a persistent buffer which is substantially smaller than the res of the image being drawn.  the second pass renders at the default requested size and scales up the image from the first pass",
	"CREDIT": "by zoidberg",
	"ISFVSN": "2.0",
	"CATEGORIES": [
		"TEST-GLSL FX"
	],
	"INPUTS": [
		{
			"NAME": "inputImage",
			"TYPE": "image"
		}
	],
	"PASSES": [
		{
			"TARGET":"bufferVariableNameA",
			"PERSISTENT": true,
			"FLOAT": true,
			"WIDTH": "$WIDTH/16.0",
			"HEIGHT": "$HEIGHT/16.0"
		},
		{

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

void main()
{
	//	first pass: read the "inputImage"- remember, we're drawing to the persistent buffer "bufferVariableNameA" on the first pass
	if (PASSINDEX == 0)	{
		gl_FragColor = IMG_THIS_NORM_PIXEL(inputImage);
	}
	//	second pass: read from "bufferVariableNameA".  output looks chunky and low-res.
	else if (PASSINDEX == 1)	{
		vec2 lowResSize = floor(RENDERSIZE / 16.0);
		gl_FragColor = deterministic_bilinear(bufferVariableNameA, isf_FragNormCoord, lowResSize);
	}
}
