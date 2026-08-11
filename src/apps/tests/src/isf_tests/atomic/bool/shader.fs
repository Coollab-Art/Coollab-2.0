/*{
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "TYPE": "bool",
            "NAME": "some_bool",
            "LABEL": "Some Bool",
            "DEFAULT": true,
            "IDENTITY": false
        }
    ]
}*/

void main() { gl_FragColor = some_bool ? vec4(0, 1, 0, 1) : vec4(1, 0, 0, 1); }
