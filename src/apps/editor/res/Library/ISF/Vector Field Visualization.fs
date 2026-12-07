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
          "LABEL": "Vector Field",
          "TYPE": "image"
        },
        
        {
            "NAME":"res",
            "LABEL":"Resolution",
            "TYPE": "float",
            "DEFAULT": 20.0,
            "MIN": 1.0,
            "MAX": 200.0

        }
    ]
}*/


const float PI = 3.1415926535;

float lumi(vec3 col){
    return dot(col,vec3(0.2,0.7,0.07));
}

vec2 loop_coord(vec2 p){
    return mod(p,1.);
}

vec2 aspect(vec2 uv){

  vec2 aspect = vec2(RENDERSIZE.x / RENDERSIZE.y, 1.0);
  return (uv - 0.5) * aspect+0.5;

}

vec2 undo_aspect(vec2 uv){

  vec2 aspect = vec2(RENDERSIZE.x / RENDERSIZE.y, 1.0);
  return (uv - 0.5) / aspect + 0.5;

}


void main() {
    vec2 texel = 1.0 / RENDERSIZE;
    vec2 uv    = isf_FragNormCoord.xy;    
    uv = aspect(uv);
    vec2 nuv = fract(uv*res)-.5;
    uv = floor(uv*res)/res;

    vec2 vec = IMG_NORM_PIXEL(inputImage, undo_aspect(uv)).xy;
    vec=normalize(vec*2.-1.);

    vec2 p_tube = nuv-clamp(dot(nuv,vec),-0.2,0.2)*vec;

    float tube = length(p_tube)-.05;
    
    float arrow = length(nuv +vec*0.2)-.1;

    arrow= min(arrow,tube);

    vec4 col = IMG_NORM_PIXEL(inputImage, undo_aspect(uv));

    col=mix(vec4((vec.xy*0.5+0.5),0.,1.),vec4(0.),step(0.,arrow));

    gl_FragColor = vec4(col.rgb, 1.0);
    
 

}  