/*{
    "DESCRIPTION": "",
    "CREDIT": "javelfraise",
    "ISFVSN": "2",
    "CATEGORIES": [
        "Generator"
    ],
    "INPUTS": [
        
        { 
          "NAME": "flowImage",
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

float lumi(vec3 col){
    return dot(col,vec3(0.2,0.7,0.07));
}

vec2 loop_coord(vec2 p){
    return abs(fract(p*.5+.5)-.5)*2.;
}

void main() {
    vec2 texel = 1.0 / RENDERSIZE;
    vec2 uv    = isf_FragNormCoord.xy;    
    

    vec3 LU = IMG_NORM_PIXEL(flowImage, (uv)).rgb;
    vec3 U  = IMG_NORM_PIXEL(flowImage, loop_coord(uv + texel * vec2( 0.0,  1.0))).rgb;
    vec3 RU = IMG_NORM_PIXEL(flowImage, loop_coord(uv + texel * vec2( 1.0,  1.0))).rgb;
    vec3 L  = IMG_NORM_PIXEL(flowImage, loop_coord(uv + texel * vec2(-1.0,  0.0))).rgb;
    vec3 R  = IMG_NORM_PIXEL(flowImage, loop_coord(uv + texel * vec2( 1.0,  0.0))).rgb;
    vec3 LD = IMG_NORM_PIXEL(flowImage, loop_coord(uv + texel * vec2(-1.0, -1.0))).rgb;
    vec3 D  = IMG_NORM_PIXEL(flowImage, loop_coord(uv + texel * vec2( 0.0, -1.0))).rgb;
    vec3 RD = IMG_NORM_PIXEL(flowImage, loop_coord(uv + texel * vec2( 1.0, -1.0))).rgb;
    vec3 dx = -2.*L - LU - LD + 2.*R + RU + RD;
    vec3 dy = 2.*U + LU + RU - 2.*D - LD - RD;
    //tensor
    vec2 vec = normalize(vec2(lumi(dx),lumi(dy)));
    vec= vec2(-vec.y,vec.x);
    vec= 0.5+0.5*vec;
    vec4 col=vec4(vec,0.,1.);

    gl_FragColor = vec4(col.rgb, 1.0);
    
 

}  