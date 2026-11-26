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
            "MAX": 13.0

        }

    ]
}*/

const int MAX_RADIUS = 20;

vec4 zone(float range,vec2 dir){
        vec3 sum_col = vec3(0.);
        float sum_lum=0., sum_lum_sq=0.;
    for(int x =0; x<MAX_RADIUS; x++){
        if(float(x)>range){break;}
        for(int y =0; y<MAX_RADIUS; y++){
            if(float(y)>range){break;}
            vec4 col = IMG_PIXEL(inputImage,gl_FragCoord.xy+vec2(x,y)*dir);
            sum_col+=col.rgb;
            float lum =dot(col.rgb,vec3(0.2,0.7,0.07)); 
            sum_lum +=lum;
            sum_lum_sq +=lum*lum;
        }
    }
    float n = (range+1.)*(range+1.);
    vec3 mean_col = sum_col / n;
    float mean_lum = sum_lum / n;
    float variance = sum_lum_sq / n- mean_lum*mean_lum;

    return vec4(mean_col,variance);
}

vec4 zmin(vec4 a, vec4 b) {
    return a.w < b.w ? a : b;
}

void main() {

    float range = floor(radius+0.5);

    vec4 current = zone(range,vec2(1.,1.));
    current = zmin(current,zone(range,vec2(-1.,1.)));
    current = zmin(current,zone(range,vec2(1.,-1.)));
    current = zmin(current,zone(range,vec2(-1.,-1.)));
    

    gl_FragColor = vec4(current.rgb, 1.);
}
