/*{
    "DESCRIPTION": "",
    "CREDIT": "javelfraise",
    "CATEGORIES": [
        "Generator"
    ],
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "NAME": "inputImage",
            "LABEL": "A",
            "TYPE": "image"
        },
        {
            "NAME": "min_in",
            "LABEL": "Min In",
            "TYPE": "float",
            "DEFAULT": 0.0,
            "MIN": 0.0,
            "MAX": 1.0
        },
        {
            "NAME": "max_in",
            "LABEL": "Max In",
            "TYPE": "float",
            "DEFAULT": 1.0,
            "MIN": 0.0,
            "MAX": 1.0
        },
        {
            "NAME": "min_out",
            "LABEL": "Min Out",
            "TYPE": "float",
            "DEFAULT": 0.0,
            "MIN": 0.0,
            "MAX": 1.0
        },
        {
            "NAME": "max_out",
            "LABEL": "Max Out",
            "TYPE": "float",
            "DEFAULT": 1.0,
            "MIN": 0.0,
            "MAX": 1.0
        }
    ]
}*/

float remap(float t, float mi, float Mi, float mo, float Mo) {
    return mo + (t - mi) / (Mi - mi) * (Mo - mo);
}

void main() {
    vec2 uv = isf_FragNormCoord;
    float t = IMG_NORM_PIXEL(inputImage, uv).x;

    float value = remap(t, min_in, max_in, min_out, max_out);
    gl_FragColor = vec4(vec3(value), 1.0);
}