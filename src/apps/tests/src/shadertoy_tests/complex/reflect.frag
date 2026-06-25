// Many different definition
float tt,bb,t,b,g,a,la;

// pp => All light / Emissive effect, op =>
vec3 pp,op;

// R2D inverted -sin
mat2 R2D(float r){return mat2(cos(r),sin(r),-sin(r),cos(r));}

// 3D Box
float bo(vec3 p,vec3 r){p=abs(p)-r;return max(max(p.x,p.y),p.z);}

// Primary first sdf definition
vec2 fb( vec3 p,float i,float s)
{   
    // ( Vertical Black Cylinder, Horizontal Substraction of Black cylinder, Vertical White Cylinder )
    vec2 h;
    
    // Vertical Blue Cylinder + Flat Gear pattern
    vec2 t = vec2(length(p.xz)-2.-clamp(sin(p.y*5.),-.2,.2)*.2,5); 

    // For hollowing the Vertical Blue Cylinder
    t.x = abs(t.x)-.2; 
    
    // Assign the p to pp
    // ( All emissive material, Bridges ? )
    pp = p;
    
    // Makes differents height for each shape defined
    pp.y += 1.-float(i)*2.;
    
    // Makes a long cube then hollowing it and find the intersection of the middle part
    a = max(abs(bo(pp,vec3(.65,2,200)))-.2,abs(pp.y)-1.);
    
    // Make Bridges to lateral cylinder
    t.x = min(t.x, mix( a, length(pp.xy-sin(p.z*.5))-.5, b) );
    
    // 
    pp.x = mix(abs(pp.x)-.7,pp.y*.5-.8,b);
    
    // Infinite duplication emissive obj and support
    pp.z = mod(pp.z,3.)-1.5;
    
    // b ???
    pp -= mix(vec3(0,1,0),vec3(0.,-1.3,0.)+sin(p.z*.5),b);        
    
    // Add all support to t.x
    t.x = min(t.x,bo(pp,vec3(.1,2,.1))); 
    
    // Lamps Height but why ???
    pp.y -= 2.;
    
    // Lamps sphere
    la = length(pp)-.1;
    
    // ???
    g += 0.1/(0.1+la*la*40.);
    
    // Addind only the sphere shape not emissive
    t.x = min(t.x,la);
    
    // ???
    t.x /= s;    
    
    // Substraction of horizontal cylinder by the vertical cylinder then adding to t.x and b ?????
    t.x = max(t.x, -( length(op.xy-vec2(-2.*b,6.-float(i)*.1))-5. ));
    
    // Intersection What ????
    t.x = max(t.x,(abs(op.y)-5.+float(i)));
    
    // Vertical Black Cylinder
    h = vec2(length(p.xz)-1.+ (pp.y*.1/float(i*2.+1.)),3);
    
    // ???
    h.x /= s;
    
    // Substraction of Vertical Black cylinder but b ???
    h.x = max(h.x,-(length(op.xy-vec2(0,6.1+3.*b-float(i)*.1))-5.));
    
    // find the intersection of the Substracted Black Cylinder and a * but b ????
    h.x = max(h.x,(abs(op.y)-5.5-5.*b+float(i)));
    
    // Save material for each obj
    t = t.x<h.x?t:h;
    
    // apply only if the loop is on his first lap
    if(i<2.){ 
        
        // Vertical white hollowed cylinder
        h = vec2(abs(length(p.xz)-1.2)-.1,6);
        
        // ???
        h.x /= s;
        
        // Substraction of Vertical White cylinder but b ???
        h.x = max(h.x,-(length(op.xy-vec2(-1.*b,6.2-float(i)*.1))-5.));    
        
        // Intersection
        h.x = max(h.x,(abs(op.y)-6.+float(i)));        

        // Save material for each obj
        t=t.x<h.x?t:h;
    }   
    return t;
}

// Main map (sdf)
vec2 sdf( vec3 p)
{  
  p.yz*=R2D(mix(-.785,-.6154,bb));
  p.xz*=R2D(mix(0.,.785,bb));
  // Assign p to op
  op=p;
  
  // Magical Courb
  b=clamp(cos(op.z*.1+iTime*.4),-.25,.25)*2.+.5;  
  
  // Infinite Duplication shape
  p.z=mod(p.z-iTime,10.)-5.;
  
  // Used for shape
  vec2 h;
  
  vec2 t=vec2(1000);
  
  // another p equivalent
  vec4 np=vec4(p,1.);
  
  // loop for make iteration of shapes and effect
  for(int i=0;i<5;i++){   
  
    // 2 Symetrie X and Z + Wavy effect on Y axe by the magical Courb
    np.xz=abs(np.xz)-2.1+sin(np.y*.5)*.5*b;
    
    // Rotate a little bit shapes every laps 
    np.xz*=R2D(-.785);
    
    // Scale up a little bit shapes every laps
    np*=2.1;
    
    // All shape applying
    h=fb(np.xyz,float(i),np.w);
    
    // Create some dark and shadow
    h.x*=0.75;
    
    // Save material for each obj
    t = t.x<h.x?t:h;   
  }
  
  // Sin wave in X axis
  h=vec2(p.y+2.+3.*cos(p.x*.35),6); 
  
  // Height limit by p.y
  h.x=max(h.x,p.y);
  
  // Down flash him
  h.x*=0.5;
  
  // Save material for each obj
  t=t.x<h.x?t:h; 
  return t;
}

// Raymarching loop
vec2 raymarching( vec3 ro,vec3 rd)
{
  vec2 dist=vec2(-3.); 
  for(int i=0;i++<128;){
  vec2 d = sdf(ro+rd*dist.x);     
    if(d.x<.001||dist.x>100.)break;
    dist.x+=d.x;dist.y=d.y;
  }
	return dist;
}

// AO
#define a(d) clamp(sdf(p+n*d).x/d,0.,1.)

// SSS
#define s(d) smoothstep(0.,1.,sdf(p+ld*d).x/d)

void mainImage( out vec4 fragColor, in vec2 fragCoord )
{
  vec2 uv = (fragCoord.xy/iResolution.xy-.5)/vec2(iResolution.y/iResolution.x,1);
  vec3 ld=normalize(vec3(-.5,.5,-.3)); // light direction
  
  tt=mod(iTime,62.82)+8.;
  bb=1.-ceil(sin(tt*.4));
  
  // Camera Calculation
  vec3 ro=vec3(uv*8.,-8.);
  vec3 rd = vec3(0.,0.,1.);

  // Color predefinition
  vec3 co;
  vec3 fo=vec3(.13,.1,.12)-length(uv)*.12; // Background
  
  vec2 dist = raymarching(ro,rd);  
  if(dist.y>0.){   
    
    // Normal Calculation
    vec3 p=ro+rd*dist.x;
    vec2 e = vec2(.001,-.001);
    #define q(s) s*sdf(p+s).x
    vec3 n=normalize(q(e.xyy)+q(e.yyx)+q(e.yxy)+q(e.xxx));
    
    // Lighting effect
    vec3 al=mix(vec3(.0,.1,.3),vec3(0.4,0.3,0.1),b);
    if(dist.y<5.) al=vec3(0);
    if(dist.y>5.) al=vec3(1),n-=0.2*ceil(abs(cos((p)*5.2))-.05),n=normalize(n);    
    float dif=max(dot(ld,n),0.);
    float fr=pow(1.+dot(n,rd),4.);
    float sp=pow(max(dot(-rd,reflect(-ld,n)),0.),40.);
    co=mix(sp+al*(a(0.05)+.2)*(dif+s(.5)),fo,min(fr,.5));
    co=mix(fo,co,exp(-.001*dist.x*dist.x*dist.x));
  }
  co=mix(co,co.xzy,length(uv*.7));
  fragColor = vec4(pow(co+g*.2*mix(vec3(1.,.5,0.),vec3(1.),sin(t*5.)*.5-.2),vec3(.45)),1);
}