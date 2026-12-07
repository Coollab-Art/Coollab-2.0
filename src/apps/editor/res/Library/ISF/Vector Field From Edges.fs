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
            "NAME":"radius",
            "LABEL":"Blur Radius",
            "TYPE": "float",
            "DEFAULT": 4.0,
            "MIN": 4.0,
            "MAX": 50.0

        },
        {
            "NAME":"use_normal",
            "LABEL":"Use Normal",
            "TYPE": "bool",
            "DEFAULT": false
        }
    ],
    "PASSES": [
        {
            "TARGET": "gradient",
            "FLOAT": true
        },
        {
            "TARGET": "BlurVertical",
            "FLOAT": true
        },
        {
            "TARGET": "BlurHorizontal",
            "FLOAT": true
        },
        {}


    ]
}*/


const float PI = 3.1415926535;

float lumi(vec3 col){
    return dot(col,vec3(0.2,0.7,0.07));
}


void main() {
    vec2 texel = 1.0 / RENDERSIZE;
    vec2 uv    = isf_FragNormCoord.xy;    

    int range = int(floor(radius+0.5));
    float sd = float(range)/6.;
    sd*=sd;
    if(PASSINDEX ==0){
        //sobel Filter

        vec3 LU = IMG_NORM_PIXEL(inputImage, uv + texel * vec2(-1.0,  1.0)).rgb;
        vec3 U  = IMG_NORM_PIXEL(inputImage, uv + texel * vec2( 0.0,  1.0)).rgb;
        vec3 RU = IMG_NORM_PIXEL(inputImage, uv + texel * vec2( 1.0,  1.0)).rgb;
        vec3 L  = IMG_NORM_PIXEL(inputImage, uv + texel * vec2(-1.0,  0.0)).rgb;
        vec3 R  = IMG_NORM_PIXEL(inputImage, uv + texel * vec2( 1.0,  0.0)).rgb;
        vec3 LD = IMG_NORM_PIXEL(inputImage, uv + texel * vec2(-1.0, -1.0)).rgb;
        vec3 D  = IMG_NORM_PIXEL(inputImage, uv + texel * vec2( 0.0, -1.0)).rgb;
        vec3 RD = IMG_NORM_PIXEL(inputImage, uv + texel * vec2( 1.0, -1.0)).rgb;
        vec3 dx = -2.*L - LU - LD + 2.*R + RU + RD;
        vec3 dy = 2.*U + LU + RU - 2.*D - LD - RD;
        //gradient
        float gx = lumi(dx);
        float gy = lumi(dy);

        vec3 color = vec3(gx,gy,0.);
        gl_FragColor = vec4(color, 1.);
    }
    if(PASSINDEX==1){
        float sum_weights=0.;
        vec3 sum_col= vec3(0.);
            for(int y =-range; y<=range; y++){
                vec3 col = IMG_NORM_PIXEL(gradient,uv.xy+vec2(0,y)*texel).rgb;
                float weight = exp(-float(y)*float(y)/(2.*sd))/(2.*PI*sd);
                sum_col+=col*weight;
                sum_weights+=weight;
            }
        vec3 color = sum_col/sum_weights;
        gl_FragColor = vec4(color, 1.);
    }
    if(PASSINDEX==2){
        float sum_weights=0.;
        vec3 sum_col= vec3(0.);
            for(int x =-range; x<=range; x++){
                vec3 col = IMG_NORM_PIXEL(BlurVertical,uv.xy+vec2(x,0)*texel).rgb;
                float weight = exp(-float(x)*float(x)/(2.*sd))/(2.*PI*sd);
                sum_col+=col*weight;
                sum_weights+=weight;
            }
        vec3 color = sum_col/sum_weights;
        gl_FragColor = vec4(color, 1.);
    }
    if(PASSINDEX==3){

        vec3 gradient = IMG_NORM_PIXEL(BlurHorizontal,isf_FragNormCoord).rgb;


        vec2 normal = vec2(gradient.x,gradient.y);
        float normal_length= length(normal);
        normal = normal_length>1e-6 ? normal/normal_length : (gradient.x >= gradient.y ? vec2(1,0) : vec2(0,1));
        vec2 tangent = vec2(-normal.y,normal.x);
        vec2 vector = use_normal? normal:tangent;

        gl_FragColor = vec4(vector*0.5+0.5,0., 1.0);

    }

    

}