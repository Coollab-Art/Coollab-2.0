



float PI = 3.14159265,n1,n2,n3,f;

mat2 R2D(float r){return mat2(cos(r),-sin(r),sin(r),cos(r));}

float chs(vec3 p, float r, float h){
  
  float w = sqrt(r*r-h*h);
  vec2 q = vec2(length(p.xz),p.y);
  
  return ((h*q.x<w*q.y)?length(q-vec2(w,h)):abs(length(q)-r))-2.;
}

float mc(float z, float m1, float m2, float time){return clamp(cos(z*m1+iTime*time)*m2,-.25,.25)*2.+.5;}

float sdf(vec3 p){
  float bz = mc(p.z,.005,1.,.4);
  float by = mc(p.y, .1,1.,1.);
  vec3 p3 = p*by;
  p.xz *= R2D(mix(iTime/4.,iTime/64.,mc(p.z,.005,1000.,.4)));
  p.xz = R2D(PI/4.*round(atan(p.z,p.x)/(PI/4.)))*p.xz-40.+mix(vec2(-iTime*10.,0.),vec2(iTime*10.-abs(sin(iTime)),0.),mc(p.z,.005,1000.,.4));
  p.xz = mod(p.xz,80.)-40.;
  p.yx = mix(p.yx*R2D(.765),+p.yx*R2D(-.765),bz);
  p.xz *= R2D(sin(iTime/2.)*p.y*.1);
  vec3 p2=p;
  for(float i = 0.;i++<2.;){  
    p.xz = (abs(p.xz)-(2.1-sin(iTime-p.y*.2))-sin(p.y*.5-iTime)*.5)*R2D(.765);
    p *= mix(1.,.85,bz);
    float co = max(dot(vec2(1.,.08),vec2(length(p.xz),p.y-35.)),-p.y);
    float ch = chs(p2, 14.-sin(iTime+p.y/4.),5.-sin(-iTime));
    float cy = dot(p3,vec3(0.,1.,0.))-6.;
    float cy2 = dot(p3,vec3(1.,-1.,0.))-5.;
    float cy3 = dot(p3,vec3(-1.,0.,1.))-10.;
    f = min(co,ch)*.5;
    #define nn(s) .1/(s*s*40.+.1)
    n1 += nn(co);
    n2 += nn(ch);
    n3 += nn(cy);
  }
  return f;
}

void mainImage( out vec4 fragColor, in vec2 fragCoord )
{
  
  vec2 uv = (fragCoord.xy/iResolution.xy-.5)/vec2(iResolution.y/iResolution.x,1.);
  
  float ex = exp(mod(iTime*6.,60.))*10.;
  uv = floor(uv*ex)/ex;
  
  vec2 R2D2 = uv*R2D(iTime/32.);
  vec3 col = vec3(0.);
  vec2 e = vec2(.001,-.001);
  
  float mcc = mc(iTime,.005,1.,.4);
  
  vec3 ro = mix(vec3(200.,200.,0.),vec3(0.,400.,.001),mcc);
  vec3 fr = normalize(vec3(0.)-ro);
  vec3 ri = normalize(cross(fr,vec3(0,1,0)));
  vec3 up = normalize(cross(ri,fr));
  vec3 rd = normalize(ri*R2D2.x+up*R2D2.y+fr*mix(2.,2.5,mcc));
  
  float d = 0.;
  
  for(float i = 0.;i++<128.;){
    
    float h = sdf(ro+rd*d);
    if(h<.001||d>500.)break;
    
    d+=h;
  }
  
  vec3 p = ro+rd*d;
  float cmc = mc(p.z,.005,1000.,.4);
  
    fragColor = vec4((mix(n1*.5*vec3(20.,.5,0.),n1*vec3(.09,20.,0.09),cmc)+mix(n2*vec3(0.,.05,20.),n2*vec3(20.,.04,.07),cmc)+mix(n3*vec3(0.,1.,1.),n3*vec3(0.,1.,0.),cmc))*.4545,1.);
}