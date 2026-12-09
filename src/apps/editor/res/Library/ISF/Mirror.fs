/*{
    "DESCRIPTION": "",
    "CREDIT": "javelfraise",
    "ISFVSN": "2",
    "CATEGORIES": [
        "Transform"
    ],
    "INPUTS": [
      {
            "NAME": "inputImage",
            "TYPE": "image"
        },
        {
            "NAME": "X",
            "TYPE": "bool",
            "DEFAULT": true
        },
        {
            "NAME": "Y",

            "TYPE": "bool",
            "DEFAULT": true
        },
        {
            "NAME": "ReverseX",
            "TYPE": "bool",
            "DEFAULT": false
        },
        {
            "NAME": "ReverseY",

            "TYPE": "bool",
            "DEFAULT": false
        }

    ]
  
}*/


void main() {
  vec2 uv = isf_FragNormCoord-0.5;
  
  if(X){
    uv.x= (float(ReverseX)*2.-1.)*abs(uv.x);
  }
  if(Y){
    uv.y= (float(ReverseY)*2.-1.)*abs(uv.y);
  } 
  uv+=0.5;
  
  vec4 color = IMG_NORM_PIXEL(inputImage, uv);
  
  gl_FragColor = vec4(color.rgb, 1.0);
}