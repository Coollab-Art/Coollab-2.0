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
        },
        
        {
            "NAME": "Restart",
            "TYPE": "event"
        },
        { 
          "NAME": "mask",
          "LABEL":"Mask",
          "TYPE": "image"
        },
        {
            "NAME":"Da",
            "LABEL": "Diffusion A",
            "TYPE": "float",
            "DEFAULT": 1.0,
            "MIN": 0.0,
            "MAX": 2.0
        },
        {
            "NAME":"Db",
            "LABEL": "Diffusion B",
            "TYPE": "float",
            "DEFAULT": 0.5,
            "MIN": 0.0,
            "MAX": 2.0
        },
        {
            "NAME":"f_input",
            "LABEL": "Feed Rate",
            "TYPE": "float",
            "DEFAULT": 0.5,
            "MIN": 0.0,
            "MAX": 1.0
        },
        {
            "NAME":"k_input",
            "LABEL": "Kill Rate",
            "TYPE": "float",
            "DEFAULT": 0.5,
            "MIN": 0.0,
            "MAX": 1.0
        }

    ],
    "PASSES": [
        {
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
        
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
        
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        {
            "TARGET": "lastData",
            "persistent": true,
            "FLOAT": true
        },
        { }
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

float remap(float t, float mi, float Mi, float mo,float Mo){

    return mo + (t - mi) / (Mi - mi) * (Mo - mo);

}

void main() {
  vec2 coord = gl_FragCoord.xy;
    if(PASSINDEX< 16){  
    vec2 state= vec2(0.);
   

    vec4 prev_color = IMG_PIXEL(lastData, coord);
    vec4 L = IMG_PIXEL(lastData, left_coord);
    vec4 R = IMG_PIXEL(lastData, right_coord);
    vec4 U = IMG_PIXEL(lastData, above_coord);
    vec4 D = IMG_PIXEL(lastData, below_coord);
    vec4 LU = IMG_PIXEL(lastData, lefta_coord);
    vec4 RU = IMG_PIXEL(lastData, righta_coord);
    vec4 LD = IMG_PIXEL(lastData, leftb_coord);
    vec4 RD = IMG_PIXEL(lastData, rightb_coord);

    float f=remap(f_input,0.,1.,0.03,0.075), k=remap(k_input,0.,1.,0.06,0.063); 
    float dt =1.;
    float A = prev_color.x;
    float B = prev_color.y;

    float laplacian_A = .2*(U.x+D.x+R.x+L.x)+0.05*(RU.x+LU.x+LD.x+RD.x)-A; 
    float laplacian_B = .2*(U.y+D.y+R.y+L.y)+0.05*(RU.y+LU.y+LD.y+RD.y)-B; 

    vec4 color= vec4(1.);
    
    color.x = A+(Da*laplacian_A-A*B*B+f*(1.-A))*dt;
    color.y = B+(Db*laplacian_B+A*B*B-(k+f)*B)*dt;

    vec4 mask_input = IMG_PIXEL(mask,coord);
    if(mask_input.a != 0.){
        color.y*= IMG_PIXEL(mask,coord).r; 
    }
    
    color.xy= clamp(color.xy,0.,1.);

    if(Restart){
        vec4 input_col = IMG_PIXEL(inputImage,coord);
        if(input_col.a!=0){
            color =vec4(1.,step(0.5,IMG_PIXEL(inputImage,coord).x),1.,1.); 
        }
        else{
            vec2 uv = isf_FragNormCoord;
            vec2 aspect = vec2(RENDERSIZE.x / RENDERSIZE.y, 1.0);
            uv = (uv - 0.5) * aspect + 0.5;
            float circle = step(0.3,length(fract(uv*7.)-0.3));
            color =vec4(1.,circle,1.,1.); 
        }
    }
    gl_FragColor = color;
    }
    else {

    float B = IMG_PIXEL(lastData, gl_FragCoord.xy).y*2.;
    gl_FragColor = vec4(vec3(B), 1.);
    
    }
  
}
