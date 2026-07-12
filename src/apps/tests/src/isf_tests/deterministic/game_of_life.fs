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
float hash_0_to_1_2D_to_1D(vec2 seed)
{
    return float_0_to_1_from_uint(uint_hash_2D_to_1D(floatBitsToUint(seed)));
}

float rand(vec2 co) {
  return hash_0_to_1_2D_to_1D(co);
}

void main() {
  if(PASSINDEX == 0) {
    vec4 inputPixelColor = vec4(0.0);
    vec2 loc = gl_FragCoord.xy;

    if ((TIME < 0.5) || (restartNow)) {
      //	randomize the start conditions
      float alive = rand(vec2(TIME + 1.0, 2.1 * TIME + 0.1) * loc);
      if (alive > 1.0 - startThresh) {
        inputPixelColor = vec4(1.0);
      }
    } else {
      vec4 color = IMG_PIXEL(lastData, loc);
      vec4 colorL = IMG_PIXEL(lastData, left_coord);
      vec4 colorR = IMG_PIXEL(lastData, right_coord);
      vec4 colorA = IMG_PIXEL(lastData, above_coord);
      vec4 colorB = IMG_PIXEL(lastData, below_coord);

      vec4 colorLA = IMG_PIXEL(lastData, lefta_coord);
      vec4 colorRA = IMG_PIXEL(lastData, righta_coord);
      vec4 colorLB = IMG_PIXEL(lastData, leftb_coord);
      vec4 colorRB = IMG_PIXEL(lastData, rightb_coord);

      float neighborSum = gray(colorL + colorR + colorA + colorB + colorLA +
                              colorRA + colorLB + colorRB);
      float state = gray(color);

      //	live cell
      if (state > 0.0) {
        if (neighborSum < 2.0) {
          //	under population
          inputPixelColor = vec4(0.0);
        } else if (neighborSum < 4.0) {
          //	status quo
          inputPixelColor = vec4(1.0);

          //	spontaneous death?
          float alive = rand(vec2(TIME + 1.0, 2.1 * TIME + 0.1) * loc);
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
        if ((neighborSum > 2.0) && (neighborSum < 4.0)) {
          //	reproduction
          inputPixelColor = vec4(1.0);
        } else if (neighborSum < 2.0) {
          //	spontaneous reproduction
          float alive = rand(vec2(TIME + 1.0, 2.1 * TIME + 0.1) * loc);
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
