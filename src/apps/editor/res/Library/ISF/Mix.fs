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
          "NAME": "imageB",
          "LABEL": "B",
          "TYPE": "image"
        },
        {
            "NAME": "Interpolation",
            "TYPE": "float",
            "DEFAULT": 0.5,
            "MIN": 0.0,
            "MAX": 1.0
        }

    ]
}*/




float lum(vec3 col){

    return dot(col,vec3(0.2,0.7,0.07));
}

void main() {
    vec2 uv = isf_FragNormCoord;
    vec4 A = IMG_NORM_PIXEL(inputImage, uv);
    vec4 B = IMG_NORM_PIXEL(imageB, uv);

    vec4 color = mix(A,B,Interpolation);
    gl_FragColor = color;
    
  
}
