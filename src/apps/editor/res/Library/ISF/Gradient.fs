/*{
    "DESCRIPTION": "",
    "CREDIT": "javelfraise",
    "ISFVSN": "2",
    "CATEGORIES": [
        "Generator"
    ],
    "INPUTS": [
        {
            "NAME": "shape",
            "LABEL":"Shape",
            "VALUES": [0, 1, 2, 3],
            "LABELS": [
                "Horizontal",
                "Vertical",
                "Radial",
                "Angular"
            ],
            "DEFAULT": 0,
            "TYPE": "long"
        },
        {
            "NAME": "offset",
            "LABEL":"Offset",
            "TYPE": "float",
            "DEFAULT": 0,
            "MIN": 0,
            "MAX": 1
        },
        {
            "NAME": "scale",
            "LABEL":"Scale",
            "TYPE": "float",
            "DEFAULT": 1,
            "MIN": 1,
            "MAX": 100
        }
    ]
  
}*/
float triangle(float t){
  return abs(fract(t*.5-0.5)-0.5)*2.;
}
#define PI 3.1415926535
void main() {
  vec2 uv = (gl_FragCoord.xy-.5*RENDERSIZE.xy)/min(RENDERSIZE.x,RENDERSIZE.y);
  float gradient;
  if(shape ==0){
    gradient = triangle(isf_FragNormCoord.x*scale+offset);
  }
  if(shape ==1){
    gradient = triangle(isf_FragNormCoord.y*scale+offset);
  }
  if(shape==2){
    gradient = triangle(length(uv)/sqrt(2.)*scale+offset);

  }
  if(shape==3){
    gradient = triangle(atan(uv.y,uv.x)/(PI)*scale+offset);

  }

  gl_FragColor = vec4(vec3(gradient), 1.0);
}