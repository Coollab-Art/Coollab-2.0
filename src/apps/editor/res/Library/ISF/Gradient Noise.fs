/*{
    "DESCRIPTION": "",
    "CREDIT": "javelfraise",
    "ISFVSN": "2",
    "CATEGORIES": [
        "Generator"
    ],
    "INPUTS": [
        {
            "NAME": "z",
            "LABEL":"Z",
            "TYPE": "float",
            "MIN": 0,
            "MAX": 100
        },
        {
            "NAME": "Octaves",
            "TYPE": "float",
            "DEFAULT": 5,
            "MIN": 1,
            "MAX": 10
        },
        {
            "NAME": "scale",
            "LABEL":"Scale",
            "TYPE": "float",
            "DEFAULT": 10,
            "MIN": 0,
            "MAX": 100
        }
    ]
  
}*/

vec3 h33(vec3 p){
  uvec3 q = floatBitsToUint(p)*123456789u+123456789u;
  q.x+=q.y*q.z;q.y+=q.x*q.z;q.z+=q.y*q.x;
  q^= q>>16u;
  q.x+=q.y*q.z;q.y+=q.x*q.z;q.z+=q.y*q.x;
  return vec3(q)/ 4294967295.0;
}

vec3 rand_unit(vec3 p){
  return normalize(h33(p)*2.-1.);

}

float gradient_noise(vec3 p){
  vec3 cell_id = floor(p);
  vec3 loc_pos = fract(p);
  vec3 interpolation = smoothstep(0.,1.,loc_pos);

  float noise = mix( 
    mix( 
      mix(dot(rand_unit(cell_id+vec3(0.,0.,0.)), loc_pos-vec3(0.,0.,0.)), dot(rand_unit(cell_id+vec3(1.,0.,0.)), loc_pos-vec3(1.,0.,0.)),interpolation.x),
      mix(dot(rand_unit(cell_id+vec3(0.,1.,0.)), loc_pos-vec3(0.,1.,0.)), dot(rand_unit(cell_id+vec3(1.,1.,0.)), loc_pos-vec3(1.,1.,0.)),interpolation.x),
      interpolation.y),
    mix(  
      mix(dot(rand_unit(cell_id+vec3(0.,0.,1.)), loc_pos-vec3(0.,0.,1.)), dot(rand_unit(cell_id+vec3(1.,0.,1.)), loc_pos-vec3(1.,0.,1.)),interpolation.x),
      mix(dot(rand_unit(cell_id+vec3(0.,1.,1.)), loc_pos-vec3(0.,1.,1.)), dot(rand_unit(cell_id+vec3(1.,1.,1.)), loc_pos-vec3(1.,1.,1.)),interpolation.x),
      interpolation.y),
      interpolation.z);

  return 0.5+0.5*noise;

}

mat2 rotation2D(float angle){

  return mat2(cos(angle),-sin(angle),sin(angle),cos(angle));

}

float fbm(vec3 p){
  float fr = 2., amp = .5;
  float noise=0.;
  for(int i =0; i<Octaves; i++){
    noise += gradient_noise(p*fr)*amp;
    p.xy*=rotation2D(2.4);
    fr*=2.; amp*=0.5;
  }
  return noise;
}


void main() {
  vec2 uv = isf_FragNormCoord;
  vec2 aspect = vec2(RENDERSIZE.x / RENDERSIZE.y, 1.0);
  uv = (uv - 0.5) * aspect + 0.5;

  float noise = fbm(vec3(uv*scale,z));
  vec3 color= vec3(noise);
  
  gl_FragColor = vec4(color, 1.0);
}