/*{
    "CREDIT": "by msfeldstein",
    "DESCRIPTION": "Forward-declared function scene() caused us to fail compilation",
    "CATEGORIES": [],
    "INPUTS": [
        {
            "NAME": "iChannel0",
            "TYPE": "image"
        }
    ]
}*/

vec4 deterministic_bilinear(sampler2D tex, vec2 normCoord, vec2 texSize) {
    vec2 pos = normCoord * texSize - 0.5;
    vec2 f = fract(pos);
    
    vec2 p00 = clamp(floor(pos) + vec2(0.0, 0.0), vec2(0.0), texSize - 1.0);
    vec2 p10 = clamp(floor(pos) + vec2(1.0, 0.0), vec2(0.0), texSize - 1.0);
    vec2 p01 = clamp(floor(pos) + vec2(0.0, 1.0), vec2(0.0), texSize - 1.0);
    vec2 p11 = clamp(floor(pos) + vec2(1.0, 1.0), vec2(0.0), texSize - 1.0);

    vec4 c00 = texture2D(tex, (p00 + 0.5) / texSize);
    vec4 c10 = texture2D(tex, (p10 + 0.5) / texSize);
    vec4 c01 = texture2D(tex, (p01 + 0.5) / texSize);
    vec4 c11 = texture2D(tex, (p11 + 0.5) / texSize);

    vec4 c0 = mix(c00, c10, f.x);
    vec4 c1 = mix(c01, c11, f.x);
    return mix(c0, c1, f.y);
}

#define STEPS 128
#define PRECISION 0.0001
#define DEPTH 50.0
#define PI 3.14159265359
#define RELIEF_Z 0.3
#define RELIEF_DEPTH 0.01

struct Ray {
  vec3 origin;
  vec3 direction;
};

struct Object {
  vec3 position;
  float distance;
  int material;
};

vec3 eye = vec3(0, 0, 0);
vec3 light = vec3(0, 0, 1);
Object scene(vec3);

float t = TIME * 0.7 + 15.0;
float sdCylinder(vec3 p, float r) { return length(p.yx) - r; }

mat3 rotZ(float a) {
  float s = sin(a);
  float c = cos(a);
  return mat3(c, -s, 0, s, c, 0, 0, 0, 1);
}
mat3 rotX(float a) {
  float s = sin(a);
  float c = cos(a);
  return mat3(1, 0, 0, 0, c, s, 0, -s, c);
}
mat3 rotY(float a) {
  float s = sin(a);
  float c = cos(a);
  return mat3(c, 0, -s, 0, 1, 0, s, 0, c);
}

vec3 getNormal(vec3 p) {
  vec2 e = vec2(PRECISION, 0);
  vec3 n =
      normalize(vec3(scene(p + e.xyy).distance - scene(p - e.xyy).distance,
                     scene(p + e.yxy).distance - scene(p - e.yxy).distance,
                     scene(p + e.yyx).distance - scene(p - e.yyx).distance));

  return n;
}

vec3 relief(vec2 p) {
  vec2 e = vec2(RELIEF_DEPTH, 0);
  vec3 n = normalize(vec3(length(deterministic_bilinear(iChannel0, p + e.xy, IMG_SIZE(iChannel0)).rgb) -
                              length(deterministic_bilinear(iChannel0, p - e.xy, IMG_SIZE(iChannel0)).rgb),
                          length(deterministic_bilinear(iChannel0, p + e.yx, IMG_SIZE(iChannel0)).rgb) -
                              length(deterministic_bilinear(iChannel0, p - e.yx, IMG_SIZE(iChannel0)).rgb),
                          RELIEF_Z));

  return n;
}

Object scene(vec3 p) {
  vec3 pc = vec3(p.x + sin(p.z), p.y + sin(p.z), p.z);
  pc.xy *= vec2(sin(p.z + pc.x + pc.y) * sin(p.z * 2.0 - pc.y * p.y) *
                    sin(pc.z - p.x * 2.0) * mix(p.x - pc.y, p.y, pc.y * p.x) +
                pc.y * p.x);
  float d = max(sdCylinder(pc, 0.2), -sdCylinder(pc, 0.1));
  return Object(p, d, 0);
}

Object march(Ray ray) {
  float t = 0.0;
  Object o;

  for (int i = 0; i < STEPS; i++) {
    o = scene(ray.origin + ray.direction * t);
    if (o.distance < PRECISION || t > DEPTH) {
      break;
    }
    t += o.distance;
  }

  return o;
}

Ray lookAt(vec3 o, vec3 t) {
  vec2 uv = (2.0 * gl_FragCoord.xy - RENDERSIZE.xy) / RENDERSIZE.xx;
  vec3 dir = normalize(t - o), up = vec3(0, 1, 0), right = cross(up, dir);
  return Ray(o, normalize(right * uv.x + cross(dir, right) * uv.y + dir));
}

void main() {
  eye.z += t;
  light.z += t;

  eye.y = light.y = -sin(eye.z);
  eye.x = light.x = -sin(eye.z);

  Ray ray = lookAt(eye, light);
  ray.direction *= rotX(-cos(eye.z + 0.4));
  ray.direction *= rotY(cos(eye.z));

  Object o = march(ray);

  float res = 5.0;
  vec3 col = deterministic_bilinear(iChannel0, o.position.xz * res, IMG_SIZE(iChannel0)).bgr;
  vec3 bm = relief(o.position.xz * res);
  vec3 n = -normalize(getNormal(o.position) + bm);

  float distance = length(light - o.position);
  float diff = max(dot(n, reflect(normalize(light - o.position), n)), 0.0);
  float spec = pow(diff, 50.0);

  col += diff * vec3(0, 0.5, 1) + spec * vec3(1, 0.5, 0);
  col *= min(1.0, 1.0 / distance);

  gl_FragColor = vec4(col, 1.0);
}