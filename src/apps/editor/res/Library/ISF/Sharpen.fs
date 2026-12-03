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
            "MAX": 100.0

        },
        {
            "NAME":"Sharpness",

            "TYPE": "float",
            "DEFAULT": 1.0,
            "MIN": 0.1,
            "MAX": 10.0

        }
    ],
    "PASSES": [
        {"TARGET":"BlurVertical"},
        {}

    ]
}*/


const float PI = 3.1415926535;

void main() {
    int range = int(floor(radius+0.5));
    float sd= range/6.;
    sd = sd*sd;

    if(PASSINDEX==0){
    float sum_weights=0.;
    vec3 sum_col= vec3(0.);
        for(int y =-range; y<=range; y++){
            vec3 col = IMG_NORM_PIXEL(inputImage,(gl_FragCoord.xy+vec2(0,y))/RENDERSIZE).rgb;
            float weight = exp(-float(y)*float(y)/(2.*sd))/(2.*PI*sd);
            sum_col+=col*weight;
            sum_weights+=weight;
        }
    vec3 color = sum_col/sum_weights;
    gl_FragColor = vec4(color, 1.);
    }
    if(PASSINDEX==1){
    float sum_weights=0.;
    vec3 sum_col= vec3(0.);
        for(int x =-range; x<=range; x++){
            vec3 col = IMG_NORM_PIXEL(BlurVertical,(gl_FragCoord.xy+vec2(x,0))/RENDERSIZE).rgb;
            float weight = exp(-float(x)*float(x)/(2.*sd))/(2.*PI*sd);
            sum_col+=col*weight;
            sum_weights+=weight;
        }
    vec3 color = sum_col/sum_weights;
    vec3 original = IMG_NORM_PIXEL(inputImage,isf_FragNormCoord.xy).rgb;
    color= original-Sharpness*(original-color);

    gl_FragColor = vec4(color, 1.);
    }

}