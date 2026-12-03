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
            "LABEL":"Radius",
            "TYPE": "float",
            "DEFAULT": 4.0,
            "MIN": 1.0,
            "MAX": 30.0

        },
        {
            "NAME":"power",
            "LABEL":"Power",
            "TYPE": "float",
            "DEFAULT": 1.0,
            "MIN": 0.1,
            "MAX": 10.0

        },
        {
            "NAME":"edge",
            "LABEL":"Edge Accentuation",
            "TYPE": "float",
            "DEFAULT": 0.01,
            "MIN": 0.0,
            "MAX": 1.0

        }
    ]
}*/

float lumi(vec3 col){
    return dot(col,vec3(0.2,0.7,0.07));

}

const float PI = 3.1415926535;

void main() {
    vec2 texel = 1.0 / RENDERSIZE;
    vec2 uv  = isf_FragNormCoord.xy;    

    int range = int(floor(radius+0.5));
    float sd= power*range/6.;
    sd = sd*sd;

    float sum_weights=0.;
    vec3 sum_col= vec3(0.);

    vec3 center_col = IMG_NORM_PIXEL(inputImage,uv).rgb;

        for(int x =-range; x<=range; x++){
        for(int y =-range; y<=range; y++){
            
            float weight = exp(-((x*x+y*y)/(2.*sd)))/(2.*PI*sd);

            vec3 col = IMG_NORM_PIXEL(inputImage,uv+texel*vec2(x,y)).rgb;
            float difference =lumi(center_col)-lumi(col);
            float difference_weight= exp(-(difference*difference)/(edge*edge));
            weight*=difference_weight;
            sum_col+=col*weight;
            sum_weights+=weight;
            
        }
        }
    vec3 color = sum_col/sum_weights;
    gl_FragColor = vec4(color, 1.);
    

}