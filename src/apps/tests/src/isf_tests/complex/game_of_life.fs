/*{
    "DESCRIPTION": "Based on Conway Game of Life",
    "CREDIT": "VIDVOX",
    "CATEGORIES": [
        "Generator"
    ],
    "INPUTS": [
        {
            "NAME": "restartNow",
            "TYPE": "event"
        },
        {
            "NAME": "startThresh",
            "TYPE": "float",
            "DEFAULT": 0.5,
            "MIN": 0,
            "MAX": 1
        },
        {
            "NAME": "randomRegrowth",
            "TYPE": "float",
            "DEFAULT": 0,
            "MIN": 0,
            "MAX": 0.1
        },
        {
            "NAME": "randomDeath",
            "TYPE": "float",
            "DEFAULT": 0,
            "MIN": 0,
            "MAX": 0.1
        }
    ],
    "PASSES": [
        {
            "TARGET": "lastData",
            "PERSISTENT": true,
            "FLOAT": true
        },
        {}
    ]
}*/

/*

Any live cell with fewer than two live neighbours dies, as if caused by
under-population. Any live cell with two or three live neighbours lives on to
the next generation. Any live cell with more than three live neighbours dies, as
if by over-population. Any dead cell with exactly three live neighbours becomes
a live cell, as if by reproduction.

*/

varying vec2 left_coord;
varying vec2 right_coord;
varying vec2 above_coord;
varying vec2 below_coord;

varying vec2 lefta_coord;
varying vec2 righta_coord;
varying vec2 leftb_coord;
varying vec2 rightb_coord;

float gray(vec4 n) { return (n.r + n.g + n.b) / 3.0; }

uint uint_hash_1D_to_1D(uint seed)
{
    // A single iteration of Bob Jenkins' One-At-A-Time hashing algorithm.
    seed += (seed << 10u);
    seed ^= (seed >> 6u);
    seed += (seed << 3u);
    seed ^= (seed >> 11u);
    seed += (seed << 15u);
    return seed;
}
uint uint_hash_2D_to_1D(uvec2 seed)
{
    return uint_hash_1D_to_1D(seed.x ^ uint_hash_1D_to_1D(seed.y));
}
float float_0_to_1_from_uint(uint x)
{
    const float UINT_MAX_AS_FLOAT = 4294967295.;
    return float(x) / UINT_MAX_AS_FLOAT;
}
float rand_at_pixel(uvec2 pixel_coord, uint salt)
{
    // Deterministic hash using exact integer inputs only.
    // Avoids float*1000 amplification before floor() which
    // causes boundary disagreements across GPUs.
    return float_0_to_1_from_uint(uint_hash_2D_to_1D(uvec2(
        uint_hash_2D_to_1D(pixel_coord), salt
    )));
}

vec4 get_pixel(vec2 offset) {
    vec2 coord = floor(gl_FragCoord.xy) + 0.5 + offset;
    return IMG_PIXEL(lastData, coord);
}

void main() {
  if(PASSINDEX == 0) {
    vec4 inputPixelColor = vec4(0.0);
    vec2 loc = gl_FragCoord.xy;

    if ((TIME < 0.5) || (restartNow)) {
      //	randomize the start conditions
      uvec2 pixel = uvec2(floor(loc));
      uint frame = uint(floor(TIME * 100.0 + 0.5));
      float alive = rand_at_pixel(pixel, frame);
      if (alive > 1.0 - startThresh) {
        inputPixelColor = vec4(1.0);
      }
    } else {
      vec4 color = get_pixel(vec2(0.0, 0.0));
      vec4 colorL = get_pixel(vec2(-1.0, 0.0));
      vec4 colorR = get_pixel(vec2(1.0, 0.0));
      vec4 colorA = get_pixel(vec2(0.0, 1.0));
      vec4 colorB = get_pixel(vec2(0.0, -1.0));

      vec4 colorLA = get_pixel(vec2(-1.0, 1.0));
      vec4 colorRA = get_pixel(vec2(1.0, 1.0));
      vec4 colorLB = get_pixel(vec2(-1.0, -1.0));
      vec4 colorRB = get_pixel(vec2(1.0, -1.0));

      // Compared against midpoints (1.5 / 2.5 / 3.5) rather than the integers
      // themselves: the sum of sampled cells lands within an ulp of an integer,
      // not exactly on it, so integer boundaries flip depending on the platform's
      // texture filtering and float rounding.
      float neighborSum = gray(colorL + colorR + colorA + colorB + colorLA +
                              colorRA + colorLB + colorRB);
      float state = gray(color);

      //	live cell
      if (state > 0.0) {
        if (neighborSum < 1.5) {
          //	under population
          inputPixelColor = vec4(0.0);
        } else if (neighborSum < 3.5) {
          //	status quo
          inputPixelColor = vec4(1.0);

          //	spontaneous death?
          float alive = rand_at_pixel(uvec2(floor(loc)), uint(floor(TIME * 100.0 + 0.5)) + 1000000u);
          if (alive > 1.0 - randomDeath) {
            inputPixelColor = vec4(0.0);
          }
        } else {
          //	over population
          inputPixelColor = vec4(0.0);
        }
      }
      //	dead cell
      else {
        if ((neighborSum > 2.5) && (neighborSum < 3.5)) {
          //	reproduction
          inputPixelColor = vec4(1.0);
        } else if (neighborSum < 1.5) {
          //	spontaneous reproduction
          float alive = rand_at_pixel(uvec2(floor(loc)), uint(floor(TIME * 100.0 + 0.5)) + 2000000u);
          if (alive > 1.0 - randomRegrowth) {
            inputPixelColor = vec4(1.0);
          }
        }
      }
    }

    gl_FragColor = inputPixelColor;
  } 
  else
  {
    gl_FragColor = IMG_THIS_PIXEL(lastData);
    gl_FragColor.a=1;
  }
}
