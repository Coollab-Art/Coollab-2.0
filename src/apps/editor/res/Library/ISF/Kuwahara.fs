/*{
    "DESCRIPTION": "",
    "CREDIT": "javelfraise",
    "ISFVSN": "2",
    "CATEGORIES": [
        "Stylize"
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

        },
        {
            "NAME": "version",
            "LABEL":"Version",
            "VALUES": [0, 1],
            "LABELS": [
                "Original",
                "Generalized"
            ],
            "DEFAULT": 0,
            "TYPE": "long"
        },
        {
            "NAME": "power",
            "LABEL":"Power",
            "TYPE": "float",
            "DEFAULT": 3.0,
            "MIN": 2.0,
            "MAX": 8.0
        }
    ]
}*/

const float PI = 3.1415926535;

float lumi(vec3 col){
    return dot(col,vec3(0.2,0.7,0.07));
}

vec4 zone(float range,vec2 dir){
        vec3 sum_col = vec3(0.);
        float sum_lum=0., sum_lum_sq=0.;
    for(int x =0; x<=range; x++){
        for(int y =0; y<=range; y++){
            vec4 col = IMG_NORM_PIXEL(inputImage,(gl_FragCoord.xy+vec2(x,y)*dir)/RENDERSIZE);
            sum_col+=col.rgb;
            float lum =lumi(col.rgb); 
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


vec3 original(float range){
    vec4 current = zone(range,vec2(1.,1.));
    current = zmin(current,zone(range,vec2(-1.,1.)));
    current = zmin(current,zone(range,vec2(1.,-1.)));
    current = zmin(current,zone(range,vec2(-1.,-1.)));
    return current.rgb;
}


vec3 generalized(float range){
    float weights[8];
    float sum_lum[8];
    float sum_lum_sq[8];
    vec3 sum_col[8];

    for(int x =-int(range); x<=int(range); x++){
        for(int y =-int(range); y<=int(range); y++){
            float len= length(vec2(x,y));
            if(len<range){
                vec4 col = IMG_NORM_PIXEL(inputImage,(gl_FragCoord.xy+vec2(x,y))/RENDERSIZE);
                // The centre in sector 4, an angle of 0: atan(0, 0) is undefined on a GPU.
                int sector = (x == 0 && y == 0) ? 4 : int(mod(floor(atan(y,x)/(2.*PI)*8.)+4.,8.));
                

                float weight =exp(-len*len/(range*range));
                weights[sector]+=weight;
                sum_col[sector]+=col.rgb*weight;
                float lum =lumi(col.rgb); 
                sum_lum[sector] +=lum*weight;
                sum_lum_sq[sector] +=lum*lum*weight;
            }        
        }
    }
    vec3 final_result = vec3(0.);
    float sector_w_sum=0.;
    for(int i =0; i<8;i++){
        vec3 mean_col = sum_col[i] / weights[i];
        float mean_lum = sum_lum[i] / weights[i];
        //standard deviation of the sector
        float sd = sqrt(max(0.,sum_lum_sq[i] / weights[i]- mean_lum*mean_lum));
        float sector_w =(1./(1.+pow(sd*255,power)));
        final_result+=sector_w*mean_col;
        sector_w_sum+=sector_w;
    }
    return final_result/sector_w_sum;

}

void main() {

    float range = floor(radius+0.5);
    vec3 color;
    if(version ==0){
        color = original(range);
    }
    if (version==1){
        color = generalized(range);
    }

    gl_FragColor = vec4(color.rgb, 1.);
}