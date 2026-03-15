/*{
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "TYPE": "float",
            "NAME": "some_float",
            "LABEL": "Some Float",
            "DEFAULT": 0.7,
            "IDENTITY": 0,
            "MIN": -2.1,
            "MAX": 3.5
        }
    ]
}*/

void main() { gl_FragColor = vec4(vec3(some_float), 1.); }
