/*{
    "CREDIT": "by VIDVOX",
    "ISFVSN": "2",
    "INPUTS": [
        {
            "NAME": "fftImage",
            "TYPE": "audioFFT",
            "MAX": 1024
        },
        {
            "NAME": "strokeSize",
            "TYPE": "float",
            "MIN": 0,
            "MAX": 0.25,
            "DEFAULT": 0.01
        },
        {
            "NAME": "gain",
            "TYPE": "float",
            "MIN": 1,
            "MAX": 5,
            "DEFAULT": 1
        },
        {
            "NAME": "minRange",
            "TYPE": "float",
            "MIN": 0,
            "MAX": 1,
            "DEFAULT": 0
        },
        {
            "NAME": "maxRange",
            "TYPE": "float",
            "MIN": 0,
            "MAX": 1,
            "DEFAULT": 0.9
        },
        {
            "NAME": "topColor",
            "TYPE": "color",
            "DEFAULT": [0, 0, 0, 0]
        },
        {
            "NAME": "bottomColor",
            "TYPE": "color",
            "DEFAULT": [0, 0.5, 0.9, 1]
        },
        {
            "NAME": "strokeColor",
            "TYPE": "color",
            "DEFAULT": [0.25, 0.25, 0.25, 1]
        }
    ]
}*/

void main() {
    vec2 loc = isf_FragNormCoord;

	//	the fftImage is 256 steps
    loc.x = loc.x * abs(maxRange - minRange) + minRange;

    vec4 fft = IMG_NORM_PIXEL(fftImage, vec2(loc.x, 0.5));
    float fftVal = gain * (fft.r + fft.g + fft.b) / 3.0;
    if(loc.y > fftVal)
        fft = topColor;
    else
        fft = bottomColor;
    if((strokeSize > 0.0) && (abs(fftVal - loc.y) < strokeSize)) {
        fft = mix(strokeColor, fft, abs(fftVal - loc.y) / strokeSize);
    }

	//(smoothstep(0.0, stroke, abs(fftVal - loc.y))) * strokeColor);
    gl_FragColor = fft;
}