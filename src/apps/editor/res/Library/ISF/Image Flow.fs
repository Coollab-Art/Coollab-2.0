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
          "NAME": "flowImage",
          "TYPE": "image"
        },
        {
            "NAME": "Restart",
            "TYPE": "event"
        },
        {
            "NAME": "Pause",
            "TYPE": "bool",
            "DEFAULT": false
        },

        {
            "NAME":"power",
            "LABEL":"Power",
            "TYPE": "float",
            "DEFAULT": 1.0,
            "MIN": -20.0,
            "MAX": 20.0

        }
    ],
    "PASSES": [
        {
            "TARGET": "Tensor",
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
        {
            "TARGET": "lastData",
            "PERSISTENT": true,
            "FLOAT": true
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


void main() {
    vec2 texel = 1.0 / RENDERSIZE;
    vec2 uv    = isf_FragNormCoord.xy;    

    int range_blur = 20;
    float sd = float(range_blur)/6.;
    sd*=sd;
    if(PASSINDEX ==0){
        //sobel Filter

        vec3 LU = IMG_NORM_PIXEL(flowImage, uv + texel * vec2(-1.0,  1.0)).rgb;
        vec3 U  = IMG_NORM_PIXEL(flowImage, uv + texel * vec2( 0.0,  1.0)).rgb;
        vec3 RU = IMG_NORM_PIXEL(flowImage, uv + texel * vec2( 1.0,  1.0)).rgb;
        vec3 L  = IMG_NORM_PIXEL(flowImage, uv + texel * vec2(-1.0,  0.0)).rgb;
        vec3 R  = IMG_NORM_PIXEL(flowImage, uv + texel * vec2( 1.0,  0.0)).rgb;
        vec3 LD = IMG_NORM_PIXEL(flowImage, uv + texel * vec2(-1.0, -1.0)).rgb;
        vec3 D  = IMG_NORM_PIXEL(flowImage, uv + texel * vec2( 0.0, -1.0)).rgb;
        vec3 RD = IMG_NORM_PIXEL(flowImage, uv + texel * vec2( 1.0, -1.0)).rgb;
        vec3 dx = -2.*L - LU - LD + 2.*R + RU + RD;
        vec3 dy = 2.*U + LU + RU - 2.*D - LD - RD;
        //tensor
        float E = dot(dx,dx);
        float F = dot(dx,dy);
        float G = dot(dy,dy);
        vec3 color = vec3(E,F,G);
        gl_FragColor = vec4(color, 1.);
    }
    if(PASSINDEX==1){
        float sum_weights=0.;
        vec3 sum_col= vec3(0.);
            for(int y =-range_blur; y<=range_blur; y++){
                vec3 col = IMG_NORM_PIXEL(Tensor,uv.xy+vec2(0,y)*texel).rgb;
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
            for(int x =-range_blur; x<=range_blur; x++){
                vec3 col = IMG_NORM_PIXEL(BlurVertical,uv.xy+vec2(x,0)*texel).rgb;
                float weight = exp(-float(x)*float(x)/(2.*sd))/(2.*PI*sd);
                sum_col+=col*weight;
                sum_weights+=weight;
            }
        vec3 color = sum_col/sum_weights;
        gl_FragColor = vec4(color, 1.);
    }
    if(PASSINDEX==3){

        

        vec3 tensor = IMG_NORM_PIXEL(BlurHorizontal,isf_FragNormCoord).rgb;
        float E = tensor.r, F = tensor.g, G = tensor.b;

        float delta = sqrt((E-G)*(E-G) + 4.*(F*F));
        float l1 = (E+G + delta )*0.5;
        float l2 = (E+G - delta )*0.5;

        vec2 normal = vec2(F,l1-E);
        float normal_length= length(normal);
        normal = normal_length>1e-6 ? normal/normal_length : (E >= G ? vec2(1,0) : vec2(0,1));
        vec2 tangent = vec2(-normal.y,normal.x);
    
        float anisotropy = (l1-l2)/(l1+l2+0.001);
        vec2 offset =power*tangent*anisotropy*texel*TIMEDELTA*60.;

        if(Pause){offset= vec2(0.);}

        vec4 col = IMG_NORM_PIXEL(lastData,loop_coord(uv-offset));

        gl_FragColor = vec4(col.rgb, 1.0);
        

    }
    
    if(Restart){
        vec4 col = IMG_NORM_PIXEL(inputImage,uv);
        
        gl_FragColor = vec4(col.rgb, 1.0);
    }

}