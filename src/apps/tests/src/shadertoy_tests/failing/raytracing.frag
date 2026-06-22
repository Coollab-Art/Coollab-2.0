//1./0.; infinite

struct Material{
  
  float diffuse;
  float specular;
  float shininess;
  float ambience;
  float reflection;
  
};

const Material material1 = Material(.514,.19,76.8,.7,1.);
const Material material2 = Material(.4,.28,124.3,.2,1.);

struct Camera{
  vec3 position;
  float focalDistance;
};

#define SPHERES_COUNT 2
struct Sphere{
  
  vec3 position;
  vec3 color;
  float radius;
  Material material;
  
} spheres[SPHERES_COUNT];

struct PointLight{

    vec3 position;
    vec3 color;
    float intensity;
} lights[1];

const Sphere sphere1 = Sphere(
    vec3(.1,0.,0.),
    vec3(.1,.1,.3),
    .08,
    material1);

const Sphere sphere2 = Sphere(
    vec3(-.1,-.05,0.),
    vec3(.3,.1,.1),
    .08,
    material1);

const Camera camera = Camera(
        vec3(0.,0.,-.3),
        .6);

PointLight light1 = PointLight(
    vec3(0.,.19,-.2),
    vec3(1.),
    35.);

#define PLANES_COUNT 6
struct Plane{
    vec3 position;
    vec3 normal;
    vec3 color;
    Material material;
} planes[PLANES_COUNT];

Plane plane1 = Plane(
    vec3(0.,-.2,0.),
    vec3(0.,1.,0.),
    vec3(.5),
    material2);
    
Plane plane2 = Plane(
    vec3(-0.3, 0., 0.), 
    vec3(1., 0., 0.), 
    vec3(0.2, 0.5, 0.6), 
    material2);

Plane plane3 = Plane(
    vec3(0.3, 0., 0.), 
    vec3(-1., 0., 0.), 
    vec3(0.2, 0.5, 0.6), 
    material2);

Plane plane4 = Plane(
    vec3(0., 0.3, 0.), 
    vec3(0., -1., 0.), 
    vec3(0.2, 0.5, 0.6), 
    material2);

Plane plane5 = Plane(
    vec3(0., 0., .12), 
    vec3(0., 0., -1.), 
    vec3(0.2, 0.5, 0.6), 
    material2);

Plane plane6 = Plane(
    vec3(0., 0., -1.), 
    vec3(0., 0., 1.), 
    vec3(0.2, 0.5, 0.6), 
    material2);

#define SPHERE 0
#define PLANE 1

void setupScene(){

    spheres[0] = sphere1;
    spheres[1] = sphere2;
    planes[0] = plane1;
    planes[1] = plane2;
    planes[2] = plane3;
    planes[3] = plane4;
    planes[4] = plane5;
    planes[5] = plane6;

    lights[0] = light1;
}

//////////////////////////////////////////////////////////////////
//                            UTILS                             //
//////////////////////////////////////////////////////////////////

bool solveQuadratic(float a, float b, float c, out float t0, out float t1){
  
  float disc = b * b - 4. * a * c;
  
  if(disc < 0.){
    return false;
  }
  
  if(disc == 0.){
    t0 = t1 = -b / (2.*a);
    return true;
  }
  
  t0 = (-b + sqrt(disc))/ (2. * a);
  t1 = (-b - sqrt(disc))/ (2. * a);
  return true;
}

Material getMaterial(int type, int index)
{
    if (type == SPHERE)
    {
        return spheres[index].material;
    }
    
    if (type == PLANE)
    {
        return planes[index].material;
    }
}

//////////////////////////////////////////////////////////////////
//                      INTERSECTION CODE                       //
//////////////////////////////////////////////////////////////////

bool intersectSphere(
    vec3 origin, 
    vec3 direction, 
    Sphere sphere, 
    out float dist, 
    out vec3 surfaceNormal, 
    out vec3 Phit)
{
    vec3 L = origin - sphere.position;
    
    float a = dot(direction, direction);
    float b = 2. * dot(direction, L);
    float c = dot(L, L) - pow(sphere.radius, 2.);
    
    float t0;
    float t1;
    
    if (solveQuadratic(a, b, c, t0, t1))
    {        
        if (t0 > t1) 
        {
        	float temp = t0;
            t0 = t1;
            t1 = temp;
        } 
 
        if (t0 < 0.)
        { 
            t0 = t1; // if t0 is negative, let's use t1 instead 
            if (t0 < 0.) return false; // both t0 and t1 are negative 
        }  
             
        dist = t0;
       
        Phit = origin + dist * direction;
        surfaceNormal = normalize(Phit - sphere.position);               
        
        return true;
    }  
     
    return false;
}


bool intersectPlane(in Plane plane, in vec3 origin, in vec3 rayDirection, out float t, out vec3 Phit){

    Phit = vec3(0.);
    float denom = dot(plane.normal,rayDirection);
    if(denom < 1e-6){
    
        vec3 p010 = plane.position - origin;
        t = dot(p010,plane.normal) / denom;
        
        Phit = origin + rayDirection * t;
        
        return (t >= 0.);
    
    }
    return false;
}

//////////////////////////////////////////////////////////////////
//                      LIGHTHING CODE                          //
//////////////////////////////////////////////////////////////////

vec3 getLitColor(in vec3 viewDir, in vec3 surfacePointPosition, in vec3 objectColor, in PointLight pointLight, in vec3 surfaceNormal, in Material material)
{
    vec3 lightVector = surfacePointPosition - pointLight.position;
    vec3 lightDir = normalize(lightVector);   
    
   	float lightIntensity = (pow(0.1, 2.) / pow(length(lightVector), 2.)) * pointLight.intensity;
    
    float coeff = -dot(lightDir, surfaceNormal);     
    
    vec3 ambient = material.ambience * objectColor;
        
    vec3 diffuse = material.diffuse * max(coeff, 0.) * objectColor * lightIntensity;
       
    vec3 halfwayDir = normalize(lightDir + viewDir);  
    vec3 specular = pow(max(-dot(surfaceNormal, halfwayDir), 0.0), material.shininess) * material.specular * objectColor * lightIntensity;
    
    vec3 color = ambient + diffuse + specular;
    
    return color;
}

void calculateShadow(vec3 pHit, inout vec3 finalColor, float ambient, int type, int index)
{
    // Intersect spheres
    vec3 shadowSurfaceNormal;
    vec3 shadowRay = lights[0].position - pHit;
    vec3 shadowRayDirection = normalize(shadowRay);
    float distanceToLight = sqrt(dot(shadowRay, shadowRay));
    vec3 shadowPhit;
    
    float dist; 
    
    for(int i = 0; i < 2; ++i)
	{
        if (type == SPHERE && index == i)
        {
            continue;  
        }
    
        if (intersectSphere(pHit, shadowRay, spheres[i], dist, shadowSurfaceNormal, shadowPhit))
        {
            if (dist > 0. && distanceToLight > dist)
            {
            	finalColor *= 2. * ambient; // Educated guess
            }
        }
    }
    
    // Intersect planes
    for(int i = 0; i < PLANES_COUNT; ++i)
	{
 		if (type == PLANE && index == i)
        {
            continue;
        }
        
        if (intersectPlane(planes[i], pHit, shadowRay, dist, shadowPhit))
        {    
            if (dist < distanceToLight)
            {                
 				finalColor *= 2. * ambient;        
            }
        }
    }     
}

//////////////////////////////////////////////////////////////////
//                         MAIN CODE                            //
//////////////////////////////////////////////////////////////////

vec3 rayTrace(in vec3 rayDirection, in vec3 rayOrigin)
{
    vec3 finalColor = vec3(0.);
	vec3 pHit = rayOrigin; 
    
    int BOUNCES = 2;
    
    int prevType = -1;
    int prevIndex = -1;
    
    vec3 passPHit;
    
    for(int bounce = 0; bounce < BOUNCES; bounce++){
       
        float dist = 1. / 0.; // Infinity :) 
        float objectHitDistance = dist;
        
        vec3 surfaceNormal;
        
        int type = -1;
        int index = -1;
        
        vec3 passColor;
 
        for (int i = 0; i < SPHERES_COUNT; ++i)
        {      
            if(prevType == SPHERE && prevIndex == i){
                continue;
            }
        
            if (intersectSphere(rayOrigin, rayDirection, spheres[i], objectHitDistance, surfaceNormal, pHit))
            {          

            
                if (objectHitDistance < dist)
                {
                    dist = objectHitDistance;
                    passColor = getLitColor(rayDirection, pHit, spheres[i].color, lights[0], surfaceNormal, spheres[i].material);
                    calculateShadow(pHit, passColor, spheres[i].material.ambience, SPHERE, i);
                    
                    type = SPHERE;
                    index = i;
                    passPHit = pHit;
                }
            }
        }

        // Intersect planes
        for(int i = 0; i < PLANES_COUNT; ++i)
        {   
            if(prevType == PLANE && prevIndex == i){
                continue;
            }
            
        
            if (intersectPlane(planes[i], rayOrigin, rayDirection, objectHitDistance, pHit))
            {

                if (objectHitDistance <= dist)
                {    
					dist = objectHitDistance;
                    passColor = getLitColor(rayDirection, pHit, planes[i].color, lights[0], planes[i].normal, planes[i].material);        
                    calculateShadow(pHit, passColor, planes[i].material.ambience, PLANE, i); 
                    
                    surfaceNormal = planes[i].normal;
                    
                    type = PLANE;
                    index = i;
                    passPHit = pHit;
                }
            }
        } 
        
        if(bounce == 0){
        
            finalColor = passColor;
        }
        else{
        
        	finalColor += getMaterial(type, index).specular * passColor;
        }
        if(type < 0) break;
        
        rayOrigin = passPHit;
        rayDirection = reflect(rayDirection,surfaceNormal);
        
        prevType = type;
        prevIndex = index;
      
    }
    
    return finalColor / float(BOUNCES);
}


void mainImage( out vec4 fragColor, in vec2 fragCoord )
{
    setupScene();

    lights[0].position.x = (iMouse.x/ iResolution.x - .5)/4.;
    lights[0].position.z = (iMouse.y/ iResolution.y - .5)/3.-.2;    

    vec2 uv = fragCoord/iResolution.xy - 0.5;
    uv.x *= (iResolution.x / iResolution.y); 
    
    vec3 clipPlanePosition = vec3(uv.x, uv.y, camera.position.z + camera.focalDistance);
    vec3 rayDirection = normalize(clipPlanePosition - camera.position);
    
    vec3 finalColor = rayTrace(rayDirection,camera.position);
    
    fragColor = vec4(finalColor,1.0);
}