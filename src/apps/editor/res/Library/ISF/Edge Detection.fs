/*{
    "DESCRIPTION": "",
    "CREDIT": "javelfraise",
    "CATEGORIES": [
        "Generator"
    ],
    "INPUTS": [
        { 
          "NAME": "inputImage",
          "TYPE": "image"
        }

    ]
}*/


varying vec2 left_coord;
varying vec2 right_coord;
varying vec2 above_coord;
varying vec2 below_coord;

varying vec2 lefta_coord;
varying vec2 righta_coord;
varying vec2 leftb_coord;
varying vec2 rightb_coord;

float lum(vec3 col){

    return dot(col,vec3(0.2,0.7,0.07));
}

void main() {
  vec2 coord = gl_FragCoord.xy;

    float LU = lum(IMG_PIXEL(inputImage, lefta_coord).rgb);
    float L = lum(IMG_PIXEL(inputImage, left_coord).rgb);
    float R = lum(IMG_PIXEL(inputImage, right_coord).rgb);
    float U = lum(IMG_PIXEL(inputImage, above_coord).rgb);
    float D = lum(IMG_PIXEL(inputImage, below_coord).rgb);
    float RU = lum(IMG_PIXEL(inputImage, righta_coord).rgb);
    float LD = lum(IMG_PIXEL(inputImage, leftb_coord).rgb);
    float RD = lum(IMG_PIXEL(inputImage, rightb_coord).rgb);

    
    float dx = -2.*L -LU -LD + 2.*R+RU+RD; 
    float dy = -2.*U -LU -RU + 2.*D+LD+RD; 
    float magnitude = length(vec2(dx,dy));

    

    gl_FragColor = vec4(vec3(magnitude), 1.);
    
    
  
}
