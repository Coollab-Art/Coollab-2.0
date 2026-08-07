/*{
	"DESCRIPTION": "a pass size expression that doesn't land on a whole pixel. VVISF keeps the evaluated size as a double and rounds only when allocating the texture, so 128/5 = 25.6 must give a 26px buffer, not 25. The second pass upscales it, making the buffer's width visible in the output.",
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
			"TARGET": "fractionalBuffer",
			"WIDTH": "$WIDTH/5.0",
			"HEIGHT": "$HEIGHT/5.0"
		},
		{
		}
	]

}*/

void main()
{
	if (PASSINDEX == 0)	{
		gl_FragColor = IMG_THIS_NORM_PIXEL(inputImage);
	}
	else	{
		gl_FragColor = IMG_THIS_NORM_PIXEL(fractionalBuffer);
	}
}
