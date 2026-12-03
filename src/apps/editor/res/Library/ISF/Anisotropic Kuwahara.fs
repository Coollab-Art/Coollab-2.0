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
            "MIN": 4.0,
            "MAX": 50.0

        },
        {
            "NAME":"an",
            "LABEL":"Anisotropy",
            "TYPE": "float",
            "DEFAULT": 1.0,
            "MIN": 0.0,
            "MAX": 2.0

        },
        
        {
            "NAME":"power",
            "LABEL":"Power",
            "TYPE": "float",
            "DEFAULT": 8.0,
            "MIN": 0.1,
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

    int range_blur = 10;
    int range = int(floor(radius+0.5));
    float sd = float(range_blur)/6.;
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

        float anisotropy = (l1-l2)/(l1+l2+1e6);

        float an_scale = 1.+anisotropy*an;

        float tangent_radius = float(range)*an_scale;
        float normal_radius = float(range)/an_scale;


        float weights[8];
        float sum_lum[8];
        float sum_lum_sq[8];
        vec3 sum_col[8];
        vec3  c0 = IMG_NORM_PIXEL(inputImage, uv).rgb;
        float l0 = lumi(c0);
        for (int i = 0; i < 8; i++) {
            weights[i] = 1.0; sum_col[i] = c0; sum_lum[i] = l0; sum_lum_sq[i] = l0*l0;
        }

       
       int ellipse_range = int(ceil(tangent_radius));
        for(int x =-ellipse_range; x<=ellipse_range; x++){
            for(int y =-ellipse_range; y<=ellipse_range; y++){
                if (x == 0 && y == 0) continue;
                vec2 ell_coord= vec2(dot(vec2(x,y),tangent)/tangent_radius,dot(vec2(x,y),normal)/normal_radius);
                float len= length(ell_coord);
                if(len<1.0){

                    vec4 col = IMG_NORM_PIXEL(inputImage,uv+vec2(x,y)*texel);
                    int sector = int(mod(floor(atan(ell_coord.y,ell_coord.x)/(2.*PI)*8.+0.5)+4.,8.));

                    float weight =exp(-len*len*4.5);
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
            float sector_w =(1./(1.+pow(sd*255.,power)));
            final_result+=sector_w*mean_col;
            sector_w_sum+=sector_w;
        }
        gl_FragColor = vec4(final_result/sector_w_sum, 1.0);

    }

    

}