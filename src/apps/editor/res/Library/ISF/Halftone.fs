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
            "NAME": "color",
            "LABEL":"Color",
            "LABEL": "",
            "VALUES": [0, 1],
            "LABELS": [
                
                "Cyan Magenta Yellow",
                "Black & White"
            ],
            "DEFAULT": 0,
            "TYPE": "long"
        },
        {
            "NAME": "scale",
            "LABEL":"Scale",
            "TYPE": "float",
            "DEFAULT": 70,
            "MIN": 0,
            "MAX": 200
        },
        {
            "NAME": "width",
            "LABEL":"Width",
            "TYPE": "float",
            "DEFAULT": 0.6,
            "MIN": 0,
            "MAX": 1
        },
        {
            "NAME": "shape",
            "LABEL":"Shape",
            "TYPE": "float",
            "DEFAULT": 2,
            "MIN": 0.1,
            "MAX": 4
        }
  
        
    ]
  
}*/

vec2 aspect(vec2 uv){

  vec2 aspect = vec2(RENDERSIZE.x / RENDERSIZE.y, 1.0);
  return (uv - 0.5) * aspect + 0.5;

}

vec2 undo_aspect(vec2 uv){

  vec2 aspect = vec2(RENDERSIZE.x / RENDERSIZE.y, 1.0);
  return (uv - 0.5) / aspect + 0.5;

}

float minkowski(vec2 p, float k){
  p= abs(p);
  return pow(pow(p.x,k)+pow(p.y,k),1./k);
}

mat2 rotation_2D(float angle){

return mat2(cos(angle),-sin(angle),sin(angle),cos(angle));

}

float halftone(vec2 uv,vec3 target_color,float angle){

  uv*=scale;
  uv*=rotation_2D(angle);
  vec2 circle_id = floor(uv);

  float min_dis =1e10;
  for(int x=-1;x<=1;x++){
  for(int y=-1;y<=1;y++){
    vec2 offset = vec2(x,y);
    
    vec4 color = IMG_NORM_PIXEL(inputImage, undo_aspect((circle_id+0.5+offset)*rotation_2D(-angle)/scale));
    float lum = 1.-dot(color.rgb,target_color);

    float dis = minkowski(circle_id+0.5+offset-uv,shape)-lum*width;

    if(dis<min_dis){min_dis=dis;}
  }
  }
  return step(min_dis,0.);

}

float halftone_lum(vec2 uv){

  uv*=scale;

  vec2 circle_id = floor(uv);

  float min_dis =1e10;
  for(int x=-1;x<=1;x++){
  for(int y=-1;y<=1;y++){
    vec2 offset = vec2(x,y);
    
    vec4 color = IMG_NORM_PIXEL(inputImage, undo_aspect((circle_id+0.5+offset)/scale));
    float lum = dot(color.rgb,vec3(0.2,0.7,0.07));

    float dis = minkowski(circle_id+0.5+offset-uv,shape)-lum*width;

    if(dis<min_dis){min_dis=dis;}
  }
  }
  return step(min_dis,0.);

}


void main() {
  vec2 uv = isf_FragNormCoord;
  uv = aspect(uv);
  
  vec3 render;
  if(color ==0){
  vec3 yellow =mix(vec3(1.),vec3(1.,1.,0.), halftone(uv,vec3(0.,0.,1.),0.));
  vec3 magenta = mix(vec3(1.),vec3(1.,0.,1.), halftone(uv,vec3(0.,1.,0.),0.52));
  vec3 cyan = mix(vec3(1.),vec3(0.,1.,1.),halftone(uv,vec3(1.,0.,0.),1.04));
  render = yellow*magenta*cyan;

  }
  else{
    render = vec3(halftone_lum(uv));
  }


 
  gl_FragColor = vec4(render, 1.0);
}