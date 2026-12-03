/*{
    "DESCRIPTION": "",
    "CREDIT": "javelfraise",
    "CATEGORIES": [
        "Generator"
    ],
    "ISFVSN":"2.0",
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
            "NAME": "diffusion",
            "LABEL": "Diffusion",
            "TYPE": "float", 
            "MIN": 0.0, 
            "MAX": 60.0,
            "DEFAULT": 60.0 
         },
         { 
            "NAME": "speed",
            "LABEL": "Speed",
            "TYPE": "float", 
            "MIN": -5.0, 
            "MAX": 5.0,
            "DEFAULT": 1.0 
         },
         { 
            "NAME": "inject",
            "LABEL": "Inject",
            "TYPE": "float", 
            "MIN": 0.0, 
            "MAX": 1.0,
            "DEFAULT": 0.0 
         },
         { 
            "NAME": "Damping",
            "TYPE": "float", 
            "MIN": 0.0, 
            "MAX": 7.0,
            "DEFAULT": 0.0 
         }


    ],
    "PASSES": [
        {
            "TARGET": "Density",
            "PERSISTENT": true,
            "FLOAT": true
        },
        {    "TARGET": "JacobiA",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiB",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiA",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiB",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiA",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiB",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiA",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiB",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiA",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiB",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiA",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiB",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiA",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiB",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiA",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiB",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiA",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiB",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiA",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiB",   "PERSISTENT": true, "FLOAT": true },
        
        {
            "TARGET": "VelocityTemp",
            "PERSISTENT": true,
            "FLOAT": true
        },
        {
            "TARGET": "Divergence",
            "PERSISTENT": true,
            "FLOAT": true
        },
        {    "TARGET": "JacobiAV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiBV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiAV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiBV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiAV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiBV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiAV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiBV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiAV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiBV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiAV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiBV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiAV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiBV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiAV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiBV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiAV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiBV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiAV",   "PERSISTENT": true, "FLOAT": true },
        {    "TARGET": "JacobiBV",   "PERSISTENT": true, "FLOAT": true },


        {
            "TARGET": "Velocity",
            "PERSISTENT": true,
            "FLOAT": true
        },


        {
            "TARGET": "Diffusion",
            "PERSISTENT": true,
            "FLOAT": true
        },
        {}

    ]
    
}*/

float remap(float t, float mi, float Mi, float mo,float Mo){

    return mo + (t - mi) / (Mi - mi) * (Mo - mo);

}
vec2 loop_coord(vec2 p){
   
    return abs(fract(p*.5+.5)-.5)*2.;
}

vec2 aspect(vec2 uv){

  vec2 aspect = vec2(RENDERSIZE.x / RENDERSIZE.y, 1.0);
  return (uv - 0.5) * aspect + 0.5;

}

vec2 undo_aspect(vec2 uv){

  vec2 aspect = vec2(RENDERSIZE.x / RENDERSIZE.y, 1.0);
  return (uv - 0.5) / aspect + 0.5;

}



void main() {
    vec2 texel = 1.0 / RENDERSIZE;
    float ratio = RENDERSIZE.x/RENDERSIZE.y;
    vec2 uv  = isf_FragNormCoord.xy;    

    
    if(PASSINDEX==0){
        
         //advection
        vec2 vel = IMG_NORM_PIXEL(Velocity, loop_coord(uv)).xy;
        vec2 advection = TIMEDELTA*vec2(vel.x/ratio,vel.y)*speed;

        vec3 density =IMG_NORM_PIXEL(Diffusion, loop_coord(uv-advection)).rgb;
        
        if(Restart){
            density =IMG_NORM_PIXEL(inputImage, uv).rgb;
        }
        gl_FragColor = vec4(density,1.);
        

    }
    else if(PASSINDEX<21){
        vec3 dl, dr, dd, du;
        if(PASSINDEX==1){
            du  = IMG_NORM_PIXEL(Density, loop_coord((uv + texel * vec2(0.0,  1.0)))).rgb;
            dl  = IMG_NORM_PIXEL(Density, loop_coord((uv + texel * vec2(-1.0,  0.0)))).rgb;
            dr  = IMG_NORM_PIXEL(Density, loop_coord((uv + texel * vec2(1.0,  0.0)))).rgb;
            dd  = IMG_NORM_PIXEL(Density, loop_coord((uv + texel * vec2(0.0,  -1.0)))).rgb;
        }
        else if(PASSINDEX%2 ==0){
            du  = IMG_NORM_PIXEL(JacobiA, loop_coord((uv + texel * vec2(0.0,  1.0)))).rgb;
            dl  = IMG_NORM_PIXEL(JacobiA, loop_coord((uv + texel * vec2(-1.0,  0.0)))).rgb;
            dr  = IMG_NORM_PIXEL(JacobiA, loop_coord((uv + texel * vec2(1.0,  0.0)))).rgb;
            dd  = IMG_NORM_PIXEL(JacobiA, loop_coord((uv + texel * vec2(0.0,  -1.0)))).rgb;
        }
        else{
            du  = IMG_NORM_PIXEL(JacobiB, loop_coord((uv + texel * vec2(0.0,  1.0)))).rgb;
            dl  = IMG_NORM_PIXEL(JacobiB, loop_coord((uv + texel * vec2(-1.0,  0.0)))).rgb;
            dr  = IMG_NORM_PIXEL(JacobiB, loop_coord((uv + texel * vec2(1.0,  0.0)))).rgb;
            dd  = IMG_NORM_PIXEL(JacobiB, loop_coord((uv + texel * vec2(0.0,  -1.0)))).rgb;
        }

        vec3 density0 =IMG_NORM_PIXEL(Density, loop_coord(uv)).rgb;
        vec3 neighbours= du+dl+dr+dd;

        float a = diffusion*TIMEDELTA*speed;

        vec3 density1 = (density0 + a*neighbours)/(1.+4.*a);

        gl_FragColor = vec4(density1,1.);
    }
    
    else if(PASSINDEX==21){
        vec2 velocity;
        
        velocity = IMG_NORM_PIXEL(Velocity, loop_coord(uv)).xy;
        
        vec2 advection = TIMEDELTA*vec2(velocity.x/ratio,velocity.y)*speed;

        velocity = IMG_NORM_PIXEL(Velocity, loop_coord(uv-advection)).xy;

        if(Restart){
            velocity =IMG_NORM_PIXEL(flowImage, loop_coord(uv)).xy*2.-1.;
        }
        velocity+=(IMG_NORM_PIXEL(flowImage, loop_coord(uv)).xy*2.-1.)*inject*TIMEDELTA;
        velocity *= 1. - Damping*TIMEDELTA; 

        if (uv.x < texel.x || uv.x > 1.0 - texel.x) velocity.x = 0.;
        if (uv.y < texel.y || uv.y > 1.0 - texel.y) velocity.y = 0.;
        

        gl_FragColor = vec4(velocity.xy,0.,1.);

    }
    else if(PASSINDEX==22){
        vec2 vu  = IMG_NORM_PIXEL(VelocityTemp, loop_coord((uv + texel * vec2(0.0,  1.0)))).xy;
        vec2 vl  = IMG_NORM_PIXEL(VelocityTemp, loop_coord((uv + texel * vec2(-1.0,  0.0)))).xy;
        vec2 vr  = IMG_NORM_PIXEL(VelocityTemp, loop_coord((uv + texel * vec2(1.0,  0.0)))).xy;
        vec2 vd  = IMG_NORM_PIXEL(VelocityTemp, loop_coord((uv + texel * vec2(0.0,  -1.0)))).xy;

        float divergence = 0.5*(vr.x-vl.x+vu.y-vd.y);
        gl_FragColor = vec4(0.,0.,divergence,1.);
    }
    else if(PASSINDEX<43){
        float l, r, d, u;
        if(PASSINDEX==23){
            u  = 0.;
            l  = 0.;
            r  = 0.;
            d  = 0.;
        }
        else if(PASSINDEX%2 ==0){
            u  = IMG_NORM_PIXEL(JacobiAV, loop_coord((uv + texel * vec2(0.0,  1.0)))).z;
            l  = IMG_NORM_PIXEL(JacobiAV, loop_coord((uv + texel * vec2(-1.0,  0.0)))).z;
            r  = IMG_NORM_PIXEL(JacobiAV, loop_coord((uv + texel * vec2(1.0,  0.0)))).z;
            d  = IMG_NORM_PIXEL(JacobiAV, loop_coord((uv + texel * vec2(0.0,  -1.0)))).z;
        }
        else{
            u  = IMG_NORM_PIXEL(JacobiBV, loop_coord((uv + texel * vec2(0.0,  1.0)))).z;
            l  = IMG_NORM_PIXEL(JacobiBV, loop_coord((uv + texel * vec2(-1.0,  0.0)))).z;
            r  = IMG_NORM_PIXEL(JacobiBV, loop_coord((uv + texel * vec2(1.0,  0.0)))).z;
            d  = IMG_NORM_PIXEL(JacobiBV, loop_coord((uv + texel * vec2(0.0,  -1.0)))).z;
        }

        float divergence = IMG_NORM_PIXEL(Divergence, loop_coord(uv)).z;

        float pressure = (l+r+u+d-divergence)*0.25;

        gl_FragColor = vec4(0.,0.,pressure,1.);
    }
    else if(PASSINDEX==43){
        float u,r,l,d;

        u  = IMG_NORM_PIXEL(JacobiBV, loop_coord((uv + texel * vec2(0.0,  1.0)))).z;
        l  = IMG_NORM_PIXEL(JacobiBV, loop_coord((uv + texel * vec2(-1.0,  0.0)))).z;
        r  = IMG_NORM_PIXEL(JacobiBV, loop_coord((uv + texel * vec2(1.0,  0.0)))).z;
        d  = IMG_NORM_PIXEL(JacobiBV, loop_coord((uv + texel * vec2(0.0,  -1.0)))).z;

        vec2 pressure_gradient = 0.5*vec2(r-l,u-d);

        vec2 velocity = IMG_NORM_PIXEL(VelocityTemp,loop_coord(uv)).xy;

        velocity-=pressure_gradient;

        if (uv.x < texel.x || uv.x > 1.0 - texel.x) velocity.x = 0.;
        if (uv.y < texel.y || uv.y > 1.0 - texel.y) velocity.y = 0.;

        gl_FragColor = vec4(velocity,0.,1.);

    }

    else if(PASSINDEX==44){

        vec3 density =IMG_NORM_PIXEL(JacobiB, loop_coord(uv)).rgb;

        gl_FragColor = vec4(density,1.);

    }

    else if(PASSINDEX==45){

        vec3 density =IMG_NORM_PIXEL(Diffusion, loop_coord(uv)).rgb;

        gl_FragColor = vec4(density,1.);

    }
    

 
}