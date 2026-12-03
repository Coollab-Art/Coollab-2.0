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
            "NAME":"power",
            "LABEL":"Power",
            "TYPE": "float",
            "DEFAULT": 1.0,
            "MIN": 0.1,
            "MAX": 10.0

        },
        {
            "NAME": "Shape",
            "TYPE": "float",
            "DEFAULT": 2.0,
            "MIN": 0.001,
            "MAX": 4.0


        }


    ]
}*/


const float PI = 3.1415926535;

float minkowski(vec2 p, float k){
    p= abs(p);
    return pow(pow(p.x,k)+pow(p.y,k),1./k);


}

void main() {
    int range = int(floor(radius+0.5));


    float sum_weights=0.;
    vec3 sum_col= vec3(0.);
        for(int x =-range; x<=range; x++){
        for(int y =-range; y<=range; y++){
            
            float weight = 1.-smoothstep(-.1,.1,minkowski(vec2(x,y),Shape)-range);

            vec3 col = IMG_NORM_PIXEL(inputImage,(gl_FragCoord.xy+vec2(x,y))/RENDERSIZE).rgb;
            float lum = dot(col,vec3(0.2,0.7,0.07));
            weight *= 1.+power*pow(lum,4.);
            
            sum_col+=col*weight;
            sum_weights+=weight;
            
        }
        }
    vec3 color = sum_col/sum_weights;
    gl_FragColor = vec4(color, 1.);
    

}