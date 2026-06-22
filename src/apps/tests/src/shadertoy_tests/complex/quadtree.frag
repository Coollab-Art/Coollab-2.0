// Far const for the raymarch loop
#define FAR  15.

// Default Scale of the cell
#define GSCALE vec3(.25);

// Align the rows 
#define OFFSET_ROWS

// Rot 2D
mat2 R2D(float r){return mat2(cos(r),sin(r),-sin(r),cos(r));}

// Hash
float hash21(vec2 f){
    uvec2 p = floatBitsToUint(f);
    p = 1664525U*(p>>1U^p.yx);
    return float(1103515245U*(p.x^(p.y>>3U)))/float(0xffffffffU);
}

// 2d Rounded Box Shape Formula
float sBoxS(vec2 p, vec2 b, float sf){
  p = abs(p) - b + sf;
  return min(max(p.x, p.y), 0.) + length(max(p, 0.)) - sf;
}

// Extrusion Formula
float opExtrusion(in float sdf, in float pz, in float h, in float sf){
    vec2 w = vec2( sdf, abs(pz) - h) + sf;
  	return min(max(w.x, w.y), 0.) + length(max(w, 0.)) - sf;   
}

// Storing the 2D SDF object value. Used for coloring later.
float gBx;

// Height map value / Simple 2D map
float hm(in vec2 p){

    // Translation XZ of the Shape
    p -= (vec2(cos(iTime), sin(iTime)))*vec2(.5, .25);
    
    // XZ Self Rotation
    p = R2D(cos(iTime/2.)*3.14159*.85)*p;
    
    // 2D shape
    float bx = sBoxS(p, vec2(1.25), .1);
    
    //Saving the shape for coloring
    gBx = bx;
    
    // Apply abs Shape modification
    return min(bx + 15., abs(bx)-.3);
 
 }

// Subdivided rectangle grid.
vec4 getGrid(vec2 p, out vec2 sc){    
   
    #ifdef OFFSET_ROWS
    // This graph is 1/2 time under or above .5 so 1/2 time we add to the p.x of the cubes
    if(mod(floor(p.y/sc.x), 2.)<.5) p.x += sc.x/2.;
    #endif
    
    // Copy of p
    vec2 q = p;
    
    // Calculate the center of the cell by the point pos and the square size
    vec2 ip = (floor(p/sc) + .5)*sc;
    
    // "create" a new p pos like if ip was at 0.,0.
    p -= ip;
    
    // Number of subdivision
    const int n = 2;
    
    //QuadTree Main Function
    for(int i = 0; i<n; i++){
    
        // Check if we are too far in the iteration
        if(hm(ip)>float(n - i)/float(n)/4.) break;
            
        // Reset the position of p
        p = q; 
        
        // Divide into 4 cube
        sc /= 2.; 
        
        // New cell center coordonate
        ip = (floor(p/sc) + .5)*sc;
        
        // "create" a new p pos like if ip was at 0.,0.
        p -= ip;
    }
    
    // returning the center cell pos by 0. for the cube and the pos in the real world.
    return vec4(p, ip);
}

// Global cell boundary distance variables.
vec3 gDir; // Cell traversing direction.
vec3 gRd; // Ray Direction Classic for the raymarch loop
float gCD; // Cell boundary distance.
// Box dimension and local XY coordinates.
vec3 gSc; 
vec2 gP;
vec4 gID;

float sdf(vec3 q3) {

    vec3 sc = GSCALE; // Scale.
    // Local coordinates and cell ID.
    vec4 p4 = getGrid(q3.xz, sc.xz); 
    vec2 p = p4.xy;
    vec2 id = p4.zw;


    // The distance from the current ray position to the cell boundary
    // wall in the direction of the unit direction ray. This is different
    // to the minimum wall distance, so you need to trace out instead
    // of merely doing a box calculation. Anyway, the following are pretty 
    // standard cell by cell traversal calculations. The resultant cell
    // distance, "gCD", is used by the "trace" and "shadow" functions to 
    // restrict the ray from overshooting, which in turn restricts artifacts.
    //vec3 rC = (gDir*sc - vec3(p.x, q3.y, p.y))/gRd;
    vec2 rC = (gDir.xz*sc.xz - p)/gRd.xz; // For 2D, this will work too.
    
    // Minimum of all distances, plus not allowing negative distances, which
    // stops the ray from tracing backwards... I'm not entirely sure it's
    // necessary here, but it stops artifacts from appearing with other 
    // non-rectangular grids.
    //gCD = max(min(min(rC.x, rC.y), rC.z), 0.) + .0015;
    gCD = max(min(rC.x, rC.y), 0.) + .001; // Adding a touch to advance to the next cell.


    // Height map / 2D sdf map for the depth of the extrusion
    float h = hm(id);
    
    // The "max" height of the extrusion and the randomness of the height
    h = clamp(h*2., 0., 1.)*.95 + (sin(hash21(id + .05)*6.28315289 + iTime)*.5 + .5)*.05;
 
    // 2D extruded cube ( so 3d ;) )
    float d2 = sBoxS(p, sc.xz/2., 0.);
    //float d2 = sBoxS(p, sc.xz/2., .25*sc.x);
    //float d2 = length(p) - sc.x/2.;
    
    // Extrusion of the 2d shape above
    float d = opExtrusion(d2, q3.y - h/2., h/2., 0.);
    
    // Beveling the top edge of all extruded box
    d -= min(-d2*2., .06)*.15;

    // Saving for the colors
    gSc = vec3(sc.x, h, sc.z);
    gP = p;
    gID = vec4(d, d2, id);
 
    return d;
}
 
float ray(vec3 ro, vec3 rd) {
    
    float d, t ,i;
    // Set the global ray direction varibles -- Used to calculate
    // the cell boundary distance inside the "map" function.
    gDir = step(0., rd) - .5;
    gRd = rd;
    
    for ( float i = 0.; i < 128.; i++) {
        d = sdf(ro + rd*t);
        if (d<.001 || t > FAR)break;
        t += min(d*.9, gCD);
    }
    return min(t, FAR);
}

float softShadow(in vec3 p, in vec3 ld, in float lDist, in float k) {
    
    float res = 1.;
    float t = 0.;

    // Set the global ray direction varibles -- Used to calculate
    // the cell boundary distance inside the "map" function.
    gDir = step(0., ld) - .5;
    gRd = ld; 

    for (int i=0; i<32; i++){
        float d = sdf(p + ld*t);
        res = min(res, k*d/t);
        if (d<0. || t>lDist) break;
        t += min(d*.9,gCD);
    }
    return clamp(res, 0., 1.);
}

vec3 render(vec3 ro, vec3 rd){

    vec3 ld = normalize(vec3(2, 1. + 4., 3));

    float t = ray(ro, rd);

    // Saving the global scale, local cell coorinates and cell ID.
    vec3 svSc = gSc;
    vec2 svP = gP;
    vec4 svGID = gID;
    
    // Saving the 2D object field from the distance function. Used for coloring.
    float svBX = gBx;

    vec3 col = vec3(0);
   
    if (t < FAR){
        vec2 e = vec2(.001,-.001);
        vec3 p = ro + rd*t;
        #define q(s) s*sdf(p+s)
        vec3 n = normalize(q(e.xyy)+q(e.yyx)+q(e.yxy)+q(e.xxx));        

        float shd = softShadow(p + n*.0015, ld, FAR, 100.);

        // Block ID and corresponding height.
        vec2 id = svGID.zw;
  
        // The rotating box used in the height function. Used for coloring.
        float bx = abs(svBX + .35) - .25;
    
        // Background color.
        vec3 bgCol = mix(vec3(.8, .8, 1)*1.1, vec3(.65, .6, .9)/1.25, hash21(id + .13));
        
        // Shape color.
        vec3 shCol = mix(vec3(1, .05, .04)*1.5, vec3(1, .1, .1)/2., hash21(id + .14));
        shCol = mix(shCol, .5 + .45*cos(6.2831*hash21(id + .15)/6. + vec3(0, 1.3, 2)*1.5 + .5), .25);
        shCol = shCol*1.3 + .05;
          
        // Color Sides
        vec3 an = abs(n);
        int face = max(an.x, an.z)<an.y? 1 : 0;
        if(face == 0){
            bgCol = mix(bgCol, bgCol*shCol*2., .95);
            shCol = mix(bgCol/2., bgCol*shCol, .5);//vec3(.7, .9, 1.2)/1.2;
            bgCol = mix(bgCol, shCol, .5);
            shCol = bgCol;
        }
        
        // Grey face.
        if(face==1){ 
            shCol = vec3(1./3.)*dot(shCol, vec3(.299, .587, .114)); 
            bgCol = shCol;              
        }
        
        // Fog
        vec3 oCol = mix(bgCol, shCol, (1. - smoothstep(0., .25, bx))*min(svSc.x*10., 1.));
        float dif = max(dot(ld, n), 0.);
        float spe = pow(max(dot(reflect(ld, n), rd), 0.), 8.);

        // Last minute edge routine. I've returned the nearest 2D object ID and 
        // dimensions from the raymarching routine, and the rest sorts itself out.
        float ew = .0075*(1. + t*.1); // Edge width.
        float h = svSc.y; // Height.
        vec2 sc = svSc.xz; // Top face dimensions.
        float rct = svGID.y;//sBoxS(svP, sc/2., .0);
        float top = max(abs(p.y - h), abs(rct)); // Top.
        float side = abs(abs(svP.x) - sc.x/2.); // Sides.
        side = max(side, abs(abs(svP.y) - sc.y/2.));
        float objEdge = min(top, side - ew*.4) - ew; // Combining.
        
        float am = pow(length(sin(n*2.)*.5 + .5)/sqrt(3.), 2.)*1.5; 
        vec3 speCol = vec3(1, .7, .4);
        col = oCol*(am*.2+dif*shd + speCol*spe*shd*4.);

        // EDGE
        col = mix(col, col*.5, 1. - smoothstep(0., .005, objEdge));

    }
    col = mix(col, vec3(0), smoothstep(.1, .99, t/FAR));
    return col; 
}

void mainImage( out vec4 fragColor, in vec2 fragCoord ) {
    
    vec2 uv = (fragCoord.xy/iResolution.xy-.5)/vec2(iResolution.y/iResolution.x,1.);
    uv += vec2(0.,.2);
    
    vec3 ro = vec3(0., 3, -5.);
    ro.xz *= R2D(iTime/8.);
    vec3 fr = normalize(vec3(0.,-1.,0.)-ro);
    vec3 ri = normalize(cross(fr,vec3(0,1,0)));
    vec3 up = normalize(cross(ri,fr));
    vec3 rd = normalize(ri*uv.x+up*uv.y+fr*1.);
    vec3 col = render(ro, rd);
    
    fragColor = vec4(pow(max(col, 0.), vec3(.6545)), 1.);    
}