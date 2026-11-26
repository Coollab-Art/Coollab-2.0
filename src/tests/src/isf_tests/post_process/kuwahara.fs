/*{
    "DESCRIPTION": "Array elements passed to out parameters, which once crashed the Vulkan backend // ",
    "CREDIT": "javelfraise",
    "ISFVSN": "2",
    "CATEGORIES": [
        "Filter"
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

void zone(float range,vec2 dir, out vec3 mean_col,out float variance){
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
    mean_col = sum_col / n;
    float mean_lum = sum_lum / n;
    variance = sum_lum_sq / n- mean_lum*mean_lum;


}

void main() {

    float range = floor(radius+0.5);

    vec3 mean_colors[4];
    float variances[4];
    zone(range,vec2(1.,1.),mean_colors[0],variances[0]);
    zone(range,vec2(-1.,1.),mean_colors[1],variances[1]);
    zone(range,vec2(1.,-1.),mean_colors[2],variances[2]);
    zone(range,vec2(-1.,-1.),mean_colors[3],variances[3]);

    vec3 color = mean_colors[0];
    float min_var = variances[0];

    for(int i =1; i<4; i++){

    if(variances[i]<min_var){
        min_var=variances[i];
        color = mean_colors[i];
    }}

    gl_FragColor = vec4(color, 1.);
        
    
  
}
