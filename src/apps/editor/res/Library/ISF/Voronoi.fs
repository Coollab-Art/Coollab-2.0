/*{
    "DESCRIPTION": "",
    "CREDIT": "javelfraise",
    "ISFVSN": "2",
    "CATEGORIES": [
        "Generator"
    ],
    "INPUTS": [
        {
            "NAME": "seed",
            "LABEL":"Seed",
            "TYPE": "float",
            "MIN": 0,
            "MAX": 100
        },
        {
            "NAME": "shape",
            "LABEL":"Shape",
            "TYPE": "float",
            "DEFAULT": 2,
            "MIN": 0,
            "MAX": 100
        },
        {
            "NAME": "scale",
            "LABEL":"Scale",
            "TYPE": "float",
            "DEFAULT": 10,
            "MIN": 0,
            "MAX": 100
        },
        {
            "NAME": "distance",
            "LABEL":"Distance",
            "TYPE": "bool",
            "DEFAULT": false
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

float minkowski(vec3 p, float k){
  p= abs(p);
  return pow(pow(p.x,k)+pow(p.y,k)+pow(p.z,k),1./k);
}

vec4 voronoi(vec3 p,float k){
  vec3 cell_id = floor(p);
  float min_dis = 1e10; vec3 min_pos = vec3(0.);

  for(int x =-1;x<=1;x++){
  for(int y =-1;y<=1;y++){
  for(int z =-1;z<=1;z++){
    vec3 offset = vec3(x,y,z);
    vec3 point_pos = cell_id+offset+h33(cell_id+offset);
    float dis = minkowski(point_pos-p,k);
    if(dis<min_dis){
      min_dis = dis;
      min_pos = point_pos;
    }
  }
  }
  }
  

  return vec4(h33(min_pos),min_dis);
}

void main() {
  vec2 uv = isf_FragNormCoord;
  vec2 aspect = vec2(RENDERSIZE.x / RENDERSIZE.y, 1.0);
  uv = (uv - 0.5) * aspect + 0.5;

  vec4 voronoi = voronoi(vec3(uv*scale,seed),shape);
  vec3 color;
  if(distance){
    color = vec3(voronoi.w);
  }
  else{
    color=voronoi.rbg;
  }

  
  gl_FragColor = vec4(color, 1.0);
}