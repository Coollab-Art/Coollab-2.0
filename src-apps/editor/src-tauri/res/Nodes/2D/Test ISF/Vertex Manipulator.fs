/*{
    "CATEGORIES": [
        "Geometry Adjustment"
    ],
    "CREDIT": "VIDVOX",
    "DESCRIPTION": "Moves the vertex points to the specified locations without correction",
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        },
        {
            "DEFAULT": [
                0,
                1000
            ],
            "MIN": [0, 0],
            "MAX":[1000, 1000],
            "LABEL": "Top Left",
            "NAME": "topleft",
            "TYPE": "point2D"
        },
        {
            "DEFAULT": [
                0,
                0
            ],
            "MIN": [0, 0],
            "MAX":[1000, 1000],
            "LABEL": "Bottom Left",
            "NAME": "bottomleft",
            "TYPE": "point2D"
        },
        {
            "DEFAULT": [
                1000,
                1000
            ],
            "MIN": [0, 0],
            "MAX":[1000, 1000],
            "LABEL": "Top Right",
            "NAME": "topright",
            "TYPE": "point2D"
        },
        {
            "DEFAULT": [
                1000,
                0
            ],
            "MIN": [0, 0],
            "MAX":[1000, 1000],
            "LABEL": "Bottom Right",
            "NAME": "bottomright",
            "TYPE": "point2D"
        }
    ],
    "ISFVSN": "2"
}
*/


void main()
{
	vec4		test = IMG_THIS_PIXEL(inputImage);
	gl_FragColor = test;
}
