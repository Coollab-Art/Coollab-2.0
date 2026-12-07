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
            "NAME": "threshold",
            "LABEL":"Threshold",
            "TYPE": "float",
            "DEFAULT": 0.5,
            "MIN": 0,
            "MAX": 1
        },
        {
            "NAME":"invert",
            "LABEL":"Invert",
            "TYPE": "bool",
            "DEFAULT": false

        }
    ]
  
}*/


void main() {
  
  float lum = dot(IMG_NORM_PIXEL(inputImage,isf_FragNormCoord.xy).rgb,vec3(0.2,0.7,0.07));
  float color = step(threshold,lum);
  if(invert){color= 1.-color;}
  gl_FragColor = vec4(vec3(color), 1.0);
}