/*{
    "DESCRIPTION": "",
    "CREDIT": "javelfraise",
    "ISFVSN": "2",
    "CATEGORIES": [
        "Generator"
    ],
    "INPUTS": [
      {
            "NAME": "inputImage",
            "TYPE": "image"
        },
        {
            "NAME": "A",
            "TYPE": "float",
            "DEFAULT": 2,
            "MIN": 0,
            "MAX": 8
        },
        {
            "NAME": "B",
            "TYPE": "float",
            "DEFAULT": 3,
            "MIN": 0,
            "MAX": 8
        },
        {
            "NAME": "C",
            "TYPE": "float",
            "DEFAULT": 6,
            "MIN": 0,
            "MAX": 8
        },
        {
            "NAME": "Scale",
            "TYPE": "float",
            "DEFAULT": 1,
            "MIN": 0,
            "MAX": 10
        },
        {
            "NAME": "Offset",
            "TYPE": "float",
            "DEFAULT": 1,
            "MIN": 0,
            "MAX": 1
        }
    ]
  
}*/
#define PI 3.1415926535

void main() {
  vec2 uv = isf_FragNormCoord;
  
  vec4 color = IMG_NORM_PIXEL(inputImage, uv);
  float lum = dot(color.rbg,vec3(0.2,0.7,0.07));

  color.rgb = (0.5+0.5*cos((lum*Scale+Offset)*2.*PI+vec3(A,B,C)));

  gl_FragColor = vec4(color.rgb, 1.0);
}