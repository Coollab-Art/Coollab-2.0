/*{
    "DESCRIPTION": "WIDTH is specified as int instead of float // GLOBAL VECTOR ENGINE: Internal Time Accumulator for Speed Control.",
    "CATEGORIES": [
        "Stylize",
        "Retro",
        "VJ"
    ],
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        },
        {
            "NAME": "tapTrigger",
            "TYPE": "event",
            "LABEL": "TAP TEMPO"
        },
        {
            "NAME": "automationSpeed",
            "TYPE": "float",
            "MIN": 0,
            "MAX": 2,
            "DEFAULT": 0.5,
            "LABEL": "INTERNAL Speed"
        },
        {
            "NAME": "sceneSelect",
            "TYPE": "float",
            "MIN": 0,
            "MAX": 20,
            "DEFAULT": 0,
            "LABEL": "Scene Select"
        },
        {
            "NAME": "macroA",
            "TYPE": "float",
            "MIN": 0,
            "MAX": 1,
            "DEFAULT": 0.5
        },
        {
            "NAME": "macroB",
            "TYPE": "float",
            "MIN": 0,
            "MAX": 1,
            "DEFAULT": 0.2
        },
        {
            "NAME": "macroC",
            "TYPE": "float",
            "MIN": 0,
            "MAX": 1,
            "DEFAULT": 0.5
        },
        {
            "NAME": "blackLevel",
            "TYPE": "float",
            "MIN": 0,
            "MAX": 0.5,
            "DEFAULT": 0.1
        },
        {
            "NAME": "startColor",
            "TYPE": "color",
            "DEFAULT": [
                0,
                1,
                0.5,
                1
            ]
        },
        {
            "NAME": "endColor",
            "TYPE": "color",
            "DEFAULT": [
                1,
                0,
                1,
                1
            ]
        }
    ],
    "PASSES": [
        {
            "TARGET": "timeBuffer",
            "WIDTH": 1,
            "HEIGHT": 1,
            "PERSISTENT": true,
            "FLOAT": true
        },
        {
            "TARGET": "bpmBuffer",
            "WIDTH": 1,
            "HEIGHT": 1,
            "PERSISTENT": true,
            "FLOAT": true
        },
        {
            "TARGET": "fb",
            "PERSISTENT": true,
            "FLOAT": true
        }
    ]
}*/

#ifdef GL_ES
precision mediump float;
#endif

// Replaced original fract(sin(...)) noise with deterministic bitwise hashing for cross-GPU consistency.
uint uint_hash_1D_to_1D(uint seed)
{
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
    // Use integer conversion instead of floatBitsToUint for cross-GPU determinism.
    // seed components are integer-valued from floor(), so ivec2 converts exactly.
    return float_0_to_1_from_uint(uint_hash_2D_to_1D(uvec2(ivec2(seed))));
}

float h21(vec2 p) {
  return hash_0_to_1_2D_to_1D(p);
}

void main() {
  // --- PASS 0: TIME ACCUMULATOR ---
  if (PASSINDEX == 0) {
    vec4 lastTime = IMG_NORM_PIXEL(timeBuffer, vec2(0.5));
    // Increment time based on speed; 0.01 is a base frame delta
    lastTime.x += 0.01 * automationSpeed;
    gl_FragColor = lastTime;
    return;
  }

  // --- PASS 1: BPM TAP ---
  if (PASSINDEX == 1) {
    vec4 data = IMG_NORM_PIXEL(bpmBuffer, vec2(0.5));
    if (tapTrigger) {
      float diff = TIME - data.y;
      if (diff > 0.1 && diff < 2.0)
        data.x = mix(data.x, 60.0 / diff, 0.5);
      data.y = TIME;
    }
    gl_FragColor = data;
    return;
  }

  // --- PASS 2: MAIN RENDER ---
  vec2 uv = isf_FragNormCoord;
  vec2 rs = RENDERSIZE;

  // Get our internal "Speed-Controlled" time
  float localTime = IMG_NORM_PIXEL(timeBuffer, vec2(0.5)).x;

  float bpm = clamp(IMG_NORM_PIXEL(bpmBuffer, vec2(0.5)).x, 40.0, 240.0);
  float beat = localTime * (bpm / 60.0);
  int scene = int(floor(sceneSelect + 0.5));

  // Use localTime to drive internal scene oscillations
  vec2 st = uv;
  if (scene == 1)
    st.x = abs(st.x - 0.5) + 0.5;
  if (scene == 4)
    st.x += sin(st.y * 10.0 + localTime) * 0.05 * macroB;
  if (scene == 6) {
    vec2 d = st - 0.5;
    st = vec2(length(d), atan(d.y, d.x) / 6.2831 + 0.5 + localTime * 0.1);
  }
  if (scene == 8)
    st.y +=
        h21(vec2(floor(st.x * 20.0), floor(localTime * 10.0))) * 0.2 * macroB;

  // Vector Engine
  float jitter =
      (h21(vec2(floor(st.y * rs.y), floor(localTime * 15.0))) - 0.5) * macroB *
      0.08;
  st.x += jitter;

  vec3 tex = IMG_NORM_PIXEL(inputImage, st).rgb;
  float l = dot(tex, vec3(0.3));
  vec2 off = 1.0 / max(rs, vec2(1.0));
  float edge =
      max(abs(dot(IMG_NORM_PIXEL(inputImage, st + off).rgb, vec3(0.3)) - l) *
                  mix(5.0, 50.0, macroA) -
              blackLevel,
          0.0);
  edge = smoothstep(blackLevel, blackLevel + 0.05, edge) * 2.5;

  vec3 vCol = mix(startColor.rgb, endColor.rgb,
                  sin(localTime * 0.5 + macroB) * 0.5 + 0.5);
  vec3 current = vCol * edge * (0.2 + l * 3.0) * mix(1.0, 10.0, macroC);

  vec2 fbUV = (uv - 0.5) * (1.0 / mix(1.0, 1.15, macroC * 0.5)) + 0.5;
  vec3 last = IMG_NORM_PIXEL(fb, fbUV).rgb;
  gl_FragColor = vec4(max(current, last * mix(0.3, 0.98, macroC)), 1.0);
}