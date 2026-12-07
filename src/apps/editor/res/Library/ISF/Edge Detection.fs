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
          "TYPE": "image"
        }

    ]
}*/




float lum(vec3 col){

    return dot(col,vec3(0.2,0.7,0.07));
}

void main() {
    vec2 uv = isf_FragNormCoord;
    vec2 texel = 1./RENDERSIZE.xy;
    float LU = lum(IMG_NORM_PIXEL(inputImage, uv-vec2(-1.,1.)*texel).rgb);
    float L = lum(IMG_NORM_PIXEL(inputImage, uv-vec2(-1.,0.)*texel).rgb);
    float R = lum(IMG_NORM_PIXEL(inputImage, uv-vec2(1.,0.)*texel).rgb);
    float U = lum(IMG_NORM_PIXEL(inputImage, uv-vec2(0.,1.)*texel).rgb);
    float D = lum(IMG_NORM_PIXEL(inputImage, uv-vec2(0.,-1.)*texel).rgb);
    float RU = lum(IMG_NORM_PIXEL(inputImage, uv-vec2(1.,1.)*texel).rgb);
    float LD = lum(IMG_NORM_PIXEL(inputImage, uv-vec2(-1.,-1.)*texel).rgb);
    float RD = lum(IMG_NORM_PIXEL(inputImage, uv-vec2(1.,-1.)*texel).rgb);

    
    float dx = -2.*L -LU -LD + 2.*R+RU+RD; 
    float dy = -2.*U -LU -RU + 2.*D+LD+RD; 
    float magnitude = length(vec2(dx,dy));

    

    gl_FragColor = vec4(vec3(magnitude), 1.);
    
    
  
}
