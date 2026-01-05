/*{
        "DESCRIPTION": "demonstrates the use of float-type inputs",
        "CREDIT": "by zoidberg",
        "ISFVSN": "2.0",
        "CATEGORIES": [
                "TEST-GLSL FX"
        ],
        "INPUTS": [
                   {
                        "NAME": "CellCount",
                        "TYPE": "float",
                        "DEFAULT": 4,
                        "MIN": 0,
                        "MAX": 10
                }
        ]
}*/

void main() {
  vec2 uv = gl_FragCoord.xy / RENDERSIZE;
  gl_FragColor = vec4(fract(uv * CellCount), 0., 1.);
}