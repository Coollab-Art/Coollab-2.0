// SaturdayShader Week 28 :
// by Joseph Fiola (http://www.joefiola.com)
// 2016-02-27

// This is a remix of Patricio Gonzalez Vivo's
// VectorField - http://patriciogonzalezvivo.github.io/glslEditor/?log=160224011512
// and @kyndinfo's Distance Field Transitions http://thebookofshaders.com/edit.html?log=160131053646

/*{
    "CREDIT": "Joseph Fiola, based on work by Patricio Gonzalez and @kyndinfo",
    "DESCRIPTION": "",
    "CATEGORIES": [
        "Generator"
    ],
    "INPUTS": [
        {
            "NAME": "zoom",
            "TYPE": "float",
            "DEFAULT": 20,
            "MIN": 1,
            "MAX": 60
        },
        {
            "NAME": "scale",
            "TYPE": "float",
            "DEFAULT": 0.25,
            "MIN": -4,
            "MAX": 4
        },
        {
            "NAME": "spin",
            "TYPE": "float",
            "DEFAULT": 0.25,
            "MIN": 0,
            "MAX": 10
        },
        {
            "NAME": "turbulanceSpeed",
            "TYPE": "float",
            "DEFAULT": 0.3,
            "MIN": 0,
            "MAX": 2
        },
        {
            "NAME": "turbulanceZoom",
            "TYPE": "float",
            "DEFAULT": 0.1,
            "MIN": 0,
            "MAX": 1
        },
        {
            "NAME": "shape",
            "TYPE": "float",
            "DEFAULT": 0,
            "MIN": 0,
            "MAX": 8
        },
        {
            "NAME": "shapeShiftSpeed",
            "TYPE": "float",
            "DEFAULT": 0.3,
            "MIN": 0,
            "MAX": 8
        },
        {
            "NAME": "rotateCanvas",
            "TYPE": "float",
            "DEFAULT": 0,
            "MIN": 0,
            "MAX": 1
        },
        {
            "NAME": "centerTile",
            "TYPE": "bool",
            "DEFAULT": true
        },
        {
            "NAME": "pos",
            "TYPE": "point2D",
            "DEFAULT": [0.5, 0.5],
            "MIN": [0, 0],
            "MAX": [1, 1]
        },
        {
            "NAME": "posOffset",
            "TYPE": "point2D",
            "DEFAULT": [0.5, 0.5],
            "MIN": [0, 0],
            "MAX": [1, 1]
        }
    ]
}*/

#ifdef GL_ES
precision mediump float;
#endif

#define PI 3.14159265359
#define TWO_PI 6.28318530718

float smoothedge(float v) {
  return smoothstep(0.0, 1.0 / RENDERSIZE.x, v) * -1.0 + 1.0;
}

float circle(vec2 p, float radius) { return length(p) - radius; }

float ring(vec2 p, float radius, float width) {
  return abs(length(p) - radius) - width;
}

// http://thndl.com/square-shaped-shaders.html
float polygon(vec2 p, int vertices, float size) {
  float a = atan(p.x, p.y) + 0.2;
  float b = 6.28319 / float(vertices);
  return cos(floor(0.5 + a / b) * b - a) * length(p) - size;
}

mat2 rotate2d(float _angle) {
  return mat2(cos(_angle), -sin(_angle), sin(_angle), cos(_angle));
}

uint uint_hash_1D_to_1D(uint seed) {
    seed += (seed << 10u); seed ^= (seed >> 6u);
    seed += (seed << 3u);  seed ^= (seed >> 11u);
    seed += (seed << 15u); return seed;
}
uint uint_hash_2D_to_1D(uvec2 seed) {
    return uint_hash_1D_to_1D(seed.x ^ uint_hash_1D_to_1D(seed.y));
}
float hash_0_to_1_2D_to_1D(vec2 seed) {
    // We cast to uint to ensure perfect determinism for integer inputs
    uvec2 u = uvec2(int(seed.x), int(seed.y));
    const float UINT_MAX_AS_FLOAT = 4294967295.;
    return float(uint_hash_2D_to_1D(u)) / UINT_MAX_AS_FLOAT;
}

float snoise(vec2 v) {
    // Deterministic 2D value noise using integer hashing
    vec2 i = floor(v) + 3; // Offset for better look
    vec2 f = fract(v);
    
    // Smooth interpolation (Hermite curve)
    vec2 u = f * f * (3.0 - 2.0 * f);
    
    // Hash the 4 corners of the grid cell
    float a = hash_0_to_1_2D_to_1D(i + vec2(0.0, 0.0));
    float b = hash_0_to_1_2D_to_1D(i + vec2(1.0, 0.0));
    float c = hash_0_to_1_2D_to_1D(i + vec2(0.0, 1.0));
    float d = hash_0_to_1_2D_to_1D(i + vec2(1.0, 1.0));
    
    // Mix the 4 corners and map to [-1.0, 1.0] to match snoise range
    float noise = mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
    return noise * 2.0 - 1.0;
}

float getShape(vec2 fpos, int i, float scale) {
  if (i == 0) {
    return polygon(fpos, 2, scale); // rectangle
  } else if (i == 1) {
    return polygon(fpos, 1, scale); // line
  } else if (i == 2) {
    return polygon(fpos, 3, scale); // triangle
  } else if (i == 3) {
    return polygon(fpos, 4, scale); // square
  } else if (i == 4) {
    return polygon(fpos, 6, scale); // hexagon
  } else if (i == 5) {
    return circle(fpos, scale); // circle
  } else if (i == 6) {
    return ring(fpos, scale, scale * 0.25); // ring1
  } else if (i == 7) {
    return ring(fpos, scale * 2.0, scale); // ring2
  } else {
    return polygon(fpos, 4, scale); // square
  }
}

void main() {
  vec2 st = gl_FragCoord.xy / RENDERSIZE.xy;
  st -= vec2(pos);
  st.x *= RENDERSIZE.x / RENDERSIZE.y;

  st = rotate2d(rotateCanvas * -TWO_PI) * st;

  st *= zoom; // Scale the coordinate system by 10

  if (centerTile)
    st += 0.5; // centers tile

  vec2 ipos = floor(st); // get the integer coords
  vec2 fpos = fract(st); // get the fractional coords

  float angle = snoise(ipos * turbulanceZoom + TIME * turbulanceSpeed) * spin;
  float scale = snoise(ipos * turbulanceZoom + TIME * turbulanceSpeed) * scale;

  fpos -= posOffset;
  fpos = rotate2d(angle * PI) * fpos;

  float t0 = mod(shape + TIME * shapeShiftSpeed, 9.0);
  float t1 = mod(shape + TIME * shapeShiftSpeed + 1.0, 9.0);
  int i0 = int(floor(t0));
  int i1 = int(floor(t1));
  float f = fract(t0);

  vec3 color = vec3(
      smoothedge(mix(getShape(fpos, i0, scale), getShape(fpos, i1, scale), f)));

  gl_FragColor = vec4(color, 1.0);
}