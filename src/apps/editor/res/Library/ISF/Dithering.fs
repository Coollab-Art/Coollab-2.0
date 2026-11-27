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
            "NAME": "type",
            "LABEL": "Dithering Type",
            "VALUES": [0, 1, 2],
            "LABELS": [
                "Bayer",
                "Noise",
                "Voronoi"
            ],
            "DEFAULT": 0,
            "TYPE": "long"
        },
        {
            "NAME": "mode",
            "LABEL":"Color Mode",
            "VALUES": [0, 1],
            "LABELS": [
                "Greyscale",
                "Color"
            ],
            "DEFAULT": 0,
            "TYPE": "long"
        },
        {
            "NAME": "offset",
            "LABEL":"Offset",
            "TYPE": "float",
            "DEFAULT": 0,
            "MIN": -1,
            "MAX": 1
        },
        {
            "NAME": "amount",
            "LABEL":"Amount",
            "TYPE": "float",
            "DEFAULT": 0.3,
            "MIN": 0,
            "MAX": 1
        },
        {
            "NAME": "seed",
            "LABEL":"Seed",
            "TYPE": "float",
            "MIN": 0,
            "MAX": 100
        },
        {
            "NAME": "scale",
            "LABEL":"Scale",
            "TYPE": "float",
            "DEFAULT": 100,
            "MIN": 0,
            "MAX": 500
        },
        {
            "NAME": "steps",
            "LABEL":"Steps",
            "TYPE": "float",
            "DEFAULT": 1,
            "MIN": 1,
            "MAX": 15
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



vec3 voronoi(vec3 p){
  vec3 cell_id = floor(p);
  float min_dis = 1e10; vec3 min_pos = vec3(0.);

  for(int x =-1;x<=1;x++){
  for(int y =-1;y<=1;y++){
  for(int z =-1;z<=1;z++){
    vec3 offset_grid = vec3(x,y,z);
    vec3 point_pos = cell_id+offset_grid+h33(cell_id+offset_grid);
    float dis = length(point_pos-p);
    if(dis<min_dis){
      min_dis = dis;
      min_pos = point_pos;
    }
  }
  }
  }
  return vec3(min_pos.xy,min_dis);
}

mat4 bayer = mat4(0.,8.,2.,10.,
                   12.,4.,14.,6.,
                   3.,11.,1.,9.,
                   15.,7.,13.,5.) * (1./16.);

vec2 aspect(vec2 uv){

  vec2 aspect = vec2(RENDERSIZE.x / RENDERSIZE.y, 1.0);
  return (uv - 0.5) * aspect + 0.5;

}

vec2 undo_aspect(vec2 uv){

  vec2 aspect = vec2(RENDERSIZE.x / RENDERSIZE.y, 1.0);
  return (uv - 0.5) / aspect + 0.5;

}


void main() {
  vec2 uv = isf_FragNormCoord;
  uv = aspect(uv);

  vec4 color;
  float noise;
  if(type ==1){

  vec2 square_coords= floor(uv*scale)/scale;
  uv= undo_aspect(square_coords);

  color = IMG_NORM_PIXEL(inputImage, uv);
  
  noise= h33(vec3(square_coords,seed)).x;
  
  }

  if(type ==0){

  vec2 square_coords= floor(uv*scale);
 
  uv= undo_aspect(square_coords/scale);

  color = IMG_NORM_PIXEL(inputImage, uv);
  
  noise= bayer[int(mod(square_coords.x,4.))][int(mod(square_coords.y,4.))];
  
  }


  if(type ==2){

  vec3 voronoi= voronoi(vec3(uv*scale,seed));
  uv= undo_aspect(voronoi.xy/scale);
  color = IMG_NORM_PIXEL(inputImage, uv);
  noise= voronoi.z;
  
  }
  float value_steps= floor(steps);
  noise = noise-0.5;
  if(mode == 0){
    float lum = dot(color.rbg,vec3(0.2,0.7,0.07));
    
    float dither = floor(lum*value_steps+0.5+offset+amount*noise)/value_steps;
    color.rgb =  vec3(dither);
  }
  if(mode == 1){
    noise = noise-0.5;
    color.rgb = floor(color.rgb*value_steps+0.5+offset+amount*noise)/value_steps;
  }
  
  gl_FragColor = vec4(color.rgb, 1.0);
}