/*{
    "IMPORTED": [],
    "CATEGORIES": [
        "Automatically Converted",
        "Shadertoy"
    ],
    "DESCRIPTION": "Our function reordering code fails on the function mm2 because it's all defined in one line // Automatically converted from https://www.shadertoy.com/view/4lS3DK by tholzer.  A hyperbolic kaleidoscope dodecahedron original created by nimitz.\nUse mouse to select shape and to rotate it.",
    "INPUTS": [
        {
            "NAME": "iMouse",
            "TYPE": "point2D"
        },
        {
            "NAME": "animatie1",
            "TYPE": "float",
            "MAX": 2,
            "DEFAULT": 0,
            "MIN": 0
        },
        {
            "NAME": "animatie2",
            "TYPE": "float",
            "MAX": 2,
            "DEFAULT": 0,
            "MIN": 0
        },
        {
            "NAME": "zoom",
            "TYPE": "float",
            "MAX": 3,
            "DEFAULT": 1.2,
            "MIN": 0
        },
        {
            "NAME": "rafel",
            "TYPE": "float",
            "MAX": 1,
            "DEFAULT": 0,
            "MIN": 0
        },
        {
            "NAME": "lines",
            "TYPE": "float",
            "MAX": 10,
            "DEFAULT": 0,
            "MIN": 0
        },
        {
            "NAME": "waves",
            "TYPE": "float",
            "MAX": 10,
            "DEFAULT": 0,
            "MIN": 0
        },
        {
            "NAME": "flower",
            "TYPE": "float",
            "MAX": 2,
            "DEFAULT": 0.5,
            "MIN": 0
        }
    ],
    "ISFVSN": "2"
}*/

//---------------------------------------------------------
// Shader:   HyperDodecahedron.glsl   by tholzer 2015-05-11
//           https://www.shadertoy.com/view/4lS3DK
// original: 'Famous solid' by nimitz (@stormoid)
//           https://www.shadertoy.com/view/ltlGWM
// modified: use mouse to select different shape types now
// tags:     hyperbolic, dodecahedron, kaleidoscope, raymarcher
//---------------------------------------------------------
/*
Quick laydown of what's going on:
 -knighty's folding technique to get dodecahedron distance (see:
https://www.shadertoy.com/view/XlX3zB) -Linear extrapolation of sphere to
"hyberbolize" the dodecahedron -Fold symmetries are used to displace, shade and
color -Cheap analytic curvature for shading (see:
https://www.shadertoy.com/view/Xts3WM) -Wave noise for bump mapping (generalized
triangle noise: https://www.shadertoy.com/view/XtX3DH) -eiffie's auto-overstep
raymarching method: https://www.shadertoy.com/view/ldSSDV -Lighting mostly from
iq
*/

#define ROTATE true
#define ITR 120
#define FAR 7.0
#define time TIME
#define TYPES 5.0

int solidType = 2; // use 0 to 4 for starting shape.

mat2 mm2(in float a) {
  float c = cos(a), s = sin(a);
  return mat2(c, -s, s, c);
}

vec3 fold(in vec3 p) {
  const vec3 nc = vec3(-0.5, -0.809017, 0.309017);
  for (int i = 0; i < 5; i++) {
    p.xy = abs(p.xy);
    float t = 2. * min(rafel, dot(p, nc));
    p -= t * nc;
  }
  return p;
}

float smax(float a, float b) {
  const float k = 2.;
  float h = 1. - clamp(.5 + .5 * (b - a) / k, 0., 1. + lines);
  return mix(b, a, h) - k * h * (1.0 - h);
}

float tri(in float x) { return abs(fract(x) - flower) * 2.; }

float map(in vec3 p) {
  vec3 fp = fold(p) - vec3(0., 0., 1.275 + waves);
  float d = mix(dot(fp, vec3(.618, 0, 1.)), length(p) - 1.15, -3.6);

  if (solidType == 1) {
    d += tri(fp.x * 8. + fp.z * 3.) * 0.05 +
         tri(fp.x * fp.y * 40. + time * 0.2) * 0.07 - 0.17;
    d += tri(fp.y * 5.) * 0.04;
    d *= 0.9;
  } else if (solidType == 2) {
    d *= 0.7;
    d +=
        sin(time + fp.z * 5. + sin(fp.x * 20. * fp.y * 8.) + 1.1) * 0.05 - 0.08;
    d += sin(fp.x * 20. * sin(fp.z * 8. + time * 0.2)) * 0.05;
    d += sin(fp.x * 20. * sin(fp.z * 8. - time * 0.3) * sin(fp.y * 10.)) * 0.05;
  } else if (solidType == 3) {
    d = smax(d + .5, -(d + sin(fp.y * 20. + time + fp.z * 10.) + 1.5) * 0.3) *
        .55;
    d += sin(max(fp.x * 1.3, max(fp.z * .5, fp.y * 1.)) * 35. + time) * 0.03;
  } else if (solidType == 4)
    d = smax(d + .5,
             -(d + sin(fp.z * 10. + sin(fp.x * 20. * fp.y * 9.) + 1.1) * 0.3 -
               0.3)) *
        .5;
  else {
    d = smax(d + .2,
             -(d + cos(fp.z * 13. + cos(fp.x * 18. * fp.y * 2.) + 2.1) * 0.5 -
               0.5)) *
        .8;
    d += tri(fp.x * 3. + fp.z * 6.) * 0.1 +
         tri(fp.x * fp.y * 4. + time * 0.2) * 0.1 - 0.17;
    d *= 0.5;
  }

  return d * 0.25;
}

float march(in vec3 ro, in vec3 rd) {
  float t = 0., stp = 0.0, os = 0.0, pd = 10.0, d = 0.;
  for (int i = 0; i < ITR; i++) {
    t += stp;
    d = map(ro + rd * t);
    if (t > FAR || abs(d) < 0.0005)
      break;
    if (d >= os) {
      os = .9 * d * d / pd;
      stp = d + os;
      pd = d;
    } else {
      stp = -os;
      pd = 1.;
      os = .001;
    }
  }
  return t;
}

vec3 normal(in vec3 p) {
  vec2 e = vec2(-1., 1.) * 0.0001;
  return normalize(e.yxx * map(p + e.yxx) + e.xxy * map(p + e.xxy) +
                   e.xyx * map(p + e.xyx) + e.yyy * map(p + e.yyy));
}

// Cheap analytic curvature: https://www.shadertoy.com/view/Xts3WM
float curv(in vec3 p) {
  vec2 e = vec2(-1., 1.) * 0.03;

  float t1 = map(p + e.yxx), t2 = map(p + e.xxy);
  float t3 = map(p + e.xyx), t4 = map(p + e.yyy);

  return .15 / (e.x * e.x) * (t1 + t2 + t3 + t4 - 4. * map(p));
}

float wav(in float x) { return sin(x * 6.283) * 0.25 + 0.25; }
vec2 wav2(in vec2 p) {
  return vec2(wav(p.x + wav(p.y * 1.5)), wav(p.y + wav(p.x * 1.5)));
}

float wavenoise(in vec2 p) {
  float z = 2.;
  float z2 = 1.;
  float rz = 0.;
  vec2 bp = p;
  rz += (wav(-time * 0.5 + p.x * (sin(-time) * 0.3 + .9) +
             wav(p.y - time * 0.2))) *
        .7 / z;
  for (float i = 0.; i <= 3.; i++) {
    vec2 dg = wav2(bp * 2.) * .8;
    dg *= mm2(time * .2);
    p += dg / z2;

    bp *= 2.4;
    z2 *= 1.05;
    z *= 2.4;
    p *= 1.4;

    rz += (wav(p.x + wav(p.y))) / z;
  }
  return rz;
}

vec3 tex(in vec3 p) {
  float rz;
  vec3 col;
  if (solidType == 1) {
    rz = p.y * 15. + p.x * 30. + p.z * 5.;
    col = (sin(vec3(.7, 2., .1 - rz * 0.2) + rz * .1 + 0.45)) * 0.5 + 0.5;
  } else if (solidType == 2) {
    rz = (sin(p.x * 0. + p.z * 20.) - p.y * 20.);
    col = (sin(vec3(2.1, .7, .1) + rz * .09 + 4.15)) * 0.5 + 0.5;
  } else if (solidType == 3) {
    rz = sin(p.z * 3. + p.x * 6.) * 0.5 + 0.5;
    col = mix(vec3(.7, 0.1, 0.), vec3(1, .5, 0.4), rz) * 0.5 + 0.05;
  } else if (solidType == 4) {
    rz = p.z * 13. + p.x * 30.;
    col = (sin(vec3(2.2, .7, .1) + rz * .1 + 4.2)) * 1.3 + 1.3;
  } else {
    rz = sin(p.z * 13.) + p.x * 23.;
    col = (sin(vec3(0.2, .9, .5) + rz * 0.4 + 2.2)) * 1.1 + 1.1;
  }
  return col;
}

// Bump mapping
float bumptex(in vec3 p) {
  if (solidType == 1)
    return wavenoise(mix(p.zy, p.yx, 1.) * 0.55);
  else if (solidType == 2)
    return wavenoise(mix(p.yz, p.xy, .5) * 0.55);
  else if (solidType == 3)
    return wavenoise(mix(p.zy, p.xy, .5) * 0.44);
  else if (solidType == 4)
    return wavenoise(mix(p.zy, p.xy, .1) * 0.55);
  else
    return wavenoise(mix(p.zy, p.xy, .2) * 0.50);
}

vec3 bump(in vec3 p, in vec3 n) {
  vec2 e = vec2(.01, 0);
  float n0 = bumptex(p);
  vec3 d = vec3(bumptex(p + e.xyy) - n0, bumptex(p + e.yxy) - n0,
                bumptex(p + e.yyx) - n0) /
           e.x;
  n = normalize(n - d * .3);
  return n;
}

float shadow(in vec3 ro, in vec3 rd, in float mint, in float tmax) {
  float res = 1.0;
  float t = mint;
  for (int i = 0; i < 15; i++) {
    float h = map(ro + rd * t);
    res = min(res, 4. * h / t);
    t += clamp(h, 0.01, .1);
    if (h < 0.001 || t > tmax)
      break;
  }
  return clamp(res, 0.0, 1.0);
}

float ao(in vec3 pos, in vec3 nor) {
  float occ = 0.0;
  float sca = 1.0;
  for (int i = 0; i < 5; i++) {
    float hr = 0.01 + 0.12 * float(i) / 4.0;
    vec3 aopos = nor * hr + pos;
    float dd = map(aopos);
    occ += -(dd - hr) * sca;
    sca *= .95;
  }
  return clamp(1.0 - 3.0 * occ, 0.0, 1.0);
}

vec3 rotx(vec3 p, float a) {
  float s = sin(a), c = cos(a);
  return vec3(p.x, c * p.y - s * p.z, s * p.y + c * p.z);
}
vec3 roty(vec3 p, float a) {
  float s = sin(a), c = cos(a);
  return vec3(c * p.x + s * p.z, p.y, -s * p.x + c * p.z);
}

void main() {

  vec2 q = gl_FragCoord.xy / RENDERSIZE.xy;
  vec2 p = q - 0.5;
  float ratio = RENDERSIZE.x / RENDERSIZE.y;
  p.x *= ratio;
  solidType = int(iMouse.x / RENDERSIZE.x * TYPES);

  // camera
  vec2 mo = iMouse.xy / RENDERSIZE.xy * 1.5 - .75;
  mo.x *= ratio;
  if (ROTATE)
    mo += vec2(animatie1, animatie2);
  vec3 ro = vec3(.0, 0.0, -7.0);
  vec3 rd = vec3(p, zoom);
  ro = rotx(ro, -mo.y * 3.0);
  ro = roty(ro, mo.x * 3.0);
  rd = rotx(rd, -mo.y * 3.0);
  rd = roty(rd, mo.x * 3.0);

  float rz = march(ro, rd);
  vec3 col = vec3(0.9);
  if (rz < FAR) {
    // setup
    vec3 pos = ro + rz * rd;
    float crv = curv(pos);
    vec3 nor = normal(pos);
    vec3 fpos = fold(pos);
    vec3 lgt = normalize(vec3(.0, 1., 0.9));
    float shd = shadow(pos, lgt, 0.02, 3.0);
    nor = bump(fpos, nor);

    // components
    float dif = max(dot(nor, lgt), 0.0) * shd;
    float bac = max(0.2 + 0.8 * dot(nor, vec3(-lgt.x, lgt.y, -lgt.z)), 0.0);
    float fre = clamp(pow(1.0 + dot(nor, rd), 3.), 0., 10.) * shd;
    vec3 haf = normalize(lgt - rd);
    float spe = pow(clamp(dot(nor, haf), 0.0, 1.0), 50.0) * shd;
    float occ = crv * 0.25 + 0.75;

    // compose
    col = 0.2 * occ + dif * vec3(1.0, 0.8, 0.6) + 0.4 * bac * vec3(1.0) * occ;
    col *= 0.5 * pow(tex(fpos), vec3(.5));
    col += .4 * fre * vec3(1.0) + .35 * spe * vec3(1.0);
    col *= ao(pos, nor);
    col = pow(col, vec3(.75)) * 1.3;
  }

  // vignetting from iq
  col *= pow(16.0 * q.x * q.y * (1.0 - q.x) * (1.0 - q.y), 0.12) * 0.8 + 0.4;

  gl_FragColor = vec4(col, 1.0);
}
