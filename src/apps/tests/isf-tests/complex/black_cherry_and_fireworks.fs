/*{
    "CREDIT": "Same -matrix problem as space_is_the_place // Enhanced by Claude, based on BlackCherryCosmos by mojovideotech",
    "CATEGORIES": [
        "space"
    ],
    "INPUTS": [
        {
            "NAME": "mouse",
            "TYPE": "point2D",
            "DEFAULT": [0, 0],
            "MAX": [1, 1],
            "MIN": [-1, -1],
            "LABEL": "Camera Position"
        },
        {
            "NAME": "speed",
            "TYPE": "float",
            "DEFAULT": 1,
            "MIN": 0,
            "MAX": 5,
            "LABEL": "Global Speed"
        },
        {
            "NAME": "zoom",
            "TYPE": "float",
            "DEFAULT": 6.9,
            "MIN": 0.5,
            "MAX": 20,
            "LABEL": "Zoom"
        },
        {
            "NAME": "brightness",
            "TYPE": "float",
            "DEFAULT": 0.15,
            "MIN": 0,
            "MAX": 1,
            "LABEL": "Star Brightness"
        },
        {
            "NAME": "saturation",
            "TYPE": "float",
            "DEFAULT": 0.9,
            "MIN": 0,
            "MAX": 1.5,
            "LABEL": "Saturation"
        },
        {
            "NAME": "cloudIntensity",
            "TYPE": "float",
            "DEFAULT": 0.067,
            "MIN": 0,
            "MAX": 0.5,
            "LABEL": "Cloud/Nebula Intensity"
        },
        {
            "NAME": "formuparam",
            "TYPE": "float",
            "DEFAULT": 0.89,
            "MIN": 0.1,
            "MAX": 1.5,
            "LABEL": "Fractal Shape"
        },
        {
            "NAME": "stepsize",
            "TYPE": "float",
            "DEFAULT": 0.39,
            "MIN": 0.05,
            "MAX": 1,
            "LABEL": "Ray Step Size"
        },
        {
            "NAME": "tile",
            "TYPE": "float",
            "DEFAULT": 0.85,
            "MIN": 0.1,
            "MAX": 3,
            "LABEL": "Space Tiling"
        },
        {
            "NAME": "distfading",
            "TYPE": "float",
            "DEFAULT": 0.56,
            "MIN": 0,
            "MAX": 1,
            "LABEL": "Distance Fading"
        },
        {
            "NAME": "transverseSpeedMult",
            "TYPE": "float",
            "DEFAULT": 2,
            "MIN": 0,
            "MAX": 10,
            "LABEL": "Drift Speed"
        },
        {
            "NAME": "rotationSpeed",
            "TYPE": "float",
            "DEFAULT": 0.04,
            "MIN": 0,
            "MAX": 0.3,
            "LABEL": "Rotation Speed"
        },
        {
            "NAME": "rotXZ",
            "TYPE": "float",
            "DEFAULT": 0.9,
            "MIN": -3.14159,
            "MAX": 3.14159,
            "LABEL": "Rotation XZ"
        },
        {
            "NAME": "rotYZ",
            "TYPE": "float",
            "DEFAULT": -0.6,
            "MIN": -3.14159,
            "MAX": 3.14159,
            "LABEL": "Rotation YZ"
        },
        {
            "NAME": "fieldStrength",
            "TYPE": "float",
            "DEFAULT": 7,
            "MIN": 1,
            "MAX": 20,
            "LABEL": "Nebula Field Strength"
        },
        {
            "NAME": "fieldIterations",
            "TYPE": "float",
            "DEFAULT": 6,
            "MIN": 2,
            "MAX": 10,
            "LABEL": "Nebula Detail"
        },
        {
            "NAME": "colorShiftR",
            "TYPE": "float",
            "DEFAULT": 0.55,
            "MIN": 0,
            "MAX": 2,
            "LABEL": "Red Channel"
        },
        {
            "NAME": "colorShiftG",
            "TYPE": "float",
            "DEFAULT": -0.5,
            "MIN": -1,
            "MAX": 2,
            "LABEL": "Green Channel"
        },
        {
            "NAME": "colorShiftB",
            "TYPE": "float",
            "DEFAULT": 1.8,
            "MIN": 0,
            "MAX": 3,
            "LABEL": "Blue Channel"
        },
        {
            "NAME": "nebulaColorR",
            "TYPE": "float",
            "DEFAULT": 1.8,
            "MIN": 0,
            "MAX": 4,
            "LABEL": "Nebula Red"
        },
        {
            "NAME": "nebulaColorG",
            "TYPE": "float",
            "DEFAULT": 1.4,
            "MIN": 0,
            "MAX": 4,
            "LABEL": "Nebula Green"
        },
        {
            "NAME": "nebulaColorB",
            "TYPE": "float",
            "DEFAULT": 1,
            "MIN": 0,
            "MAX": 4,
            "LABEL": "Nebula Blue"
        },
        {
            "NAME": "colorCycleSpeed",
            "TYPE": "float",
            "DEFAULT": 0.01,
            "MIN": 0,
            "MAX": 0.2,
            "LABEL": "Color Cycle Speed"
        },
        {
            "NAME": "colorMixAmount",
            "TYPE": "float",
            "DEFAULT": 0.5,
            "MIN": 0,
            "MAX": 1,
            "LABEL": "Color Mix Amount"
        },
        {
            "NAME": "bgBlendMode",
            "TYPE": "float",
            "DEFAULT": 0.8,
            "MIN": 0,
            "MAX": 1,
            "LABEL": "BG Blue-Green Blend"
        },
        {
            "NAME": "starScale",
            "TYPE": "float",
            "DEFAULT": 0.01,
            "MIN": 0.001,
            "MAX": 0.1,
            "LABEL": "Star Scale"
        },
        {
            "NAME": "depthFeel",
            "TYPE": "float",
            "DEFAULT": 0.003,
            "MIN": 0,
            "MAX": 0.02,
            "LABEL": "Z-Depth Speed"
        },
        {
            "NAME": "gamma",
            "TYPE": "float",
            "DEFAULT": 1,
            "MIN": 0.3,
            "MAX": 3,
            "LABEL": "Gamma"
        },
        {
            "NAME": "contrast",
            "TYPE": "float",
            "DEFAULT": 1,
            "MIN": 0.5,
            "MAX": 2,
            "LABEL": "Contrast"
        },
        {
            "NAME": "invertColors",
            "TYPE": "bool",
            "DEFAULT": false,
            "LABEL": "Invert Colors"
        },
        {
            "NAME": "mirrorX",
            "TYPE": "bool",
            "DEFAULT": false,
            "LABEL": "Mirror X"
        },
        {
            "NAME": "mirrorY",
            "TYPE": "bool",
            "DEFAULT": false,
            "LABEL": "Mirror Y"
        },
        {
            "NAME": "enableFireworks",
            "TYPE": "bool",
            "DEFAULT": true,
            "LABEL": "Enable Fireworks"
        },
        {
            "NAME": "fwBrightness",
            "TYPE": "float",
            "DEFAULT": 1.5,
            "MIN": 0,
            "MAX": 5,
            "LABEL": "FW Brightness"
        },
        {
            "NAME": "fwDensity",
            "TYPE": "float",
            "DEFAULT": 3,
            "MIN": 1,
            "MAX": 8,
            "LABEL": "FW Density (count)"
        },
        {
            "NAME": "fwSpeed",
            "TYPE": "float",
            "DEFAULT": 1,
            "MIN": 0.1,
            "MAX": 4,
            "LABEL": "FW Speed"
        },
        {
            "NAME": "fwSize",
            "TYPE": "float",
            "DEFAULT": 0.4,
            "MIN": 0.05,
            "MAX": 1,
            "LABEL": "FW Size"
        },
        {
            "NAME": "fwTrails",
            "TYPE": "float",
            "DEFAULT": 0.7,
            "MIN": 0,
            "MAX": 1,
            "LABEL": "FW Trail Length"
        },
        {
            "NAME": "fwSparkCount",
            "TYPE": "float",
            "DEFAULT": 30,
            "MIN": 8,
            "MAX": 80,
            "LABEL": "FW Sparks Per Burst"
        },
        {
            "NAME": "fwGravity",
            "TYPE": "float",
            "DEFAULT": 0.8,
            "MIN": 0,
            "MAX": 2,
            "LABEL": "FW Gravity"
        },
        {
            "NAME": "fwColorMode",
            "TYPE": "float",
            "DEFAULT": 0,
            "MIN": 0,
            "MAX": 4,
            "LABEL": "FW Color Mode (0-4)"
        },
        {
            "NAME": "fwColorR",
            "TYPE": "float",
            "DEFAULT": 1,
            "MIN": 0,
            "MAX": 1,
            "LABEL": "FW Custom Red"
        },
        {
            "NAME": "fwColorG",
            "TYPE": "float",
            "DEFAULT": 0.4,
            "MIN": 0,
            "MAX": 1,
            "LABEL": "FW Custom Green"
        },
        {
            "NAME": "fwColorB",
            "TYPE": "float",
            "DEFAULT": 0.2,
            "MIN": 0,
            "MAX": 1,
            "LABEL": "FW Custom Blue"
        },
        {
            "NAME": "fwRise",
            "TYPE": "bool",
            "DEFAULT": true,
            "LABEL": "FW Show Launch Trail"
        },
        {
            "NAME": "fwSpread",
            "TYPE": "float",
            "DEFAULT": 1,
            "MIN": 0.3,
            "MAX": 3,
            "LABEL": "FW Spread"
        },
        {
            "NAME": "fwFlicker",
            "TYPE": "float",
            "DEFAULT": 0.5,
            "MIN": 0,
            "MAX": 1,
            "LABEL": "FW Flicker"
        },
        {
            "NAME": "fwGlowSize",
            "TYPE": "float",
            "DEFAULT": 0.015,
            "MIN": 0.002,
            "MAX": 0.06,
            "LABEL": "FW Spark Glow"
        },
        {
            "NAME": "fwSecondary",
            "TYPE": "bool",
            "DEFAULT": true,
            "LABEL": "FW Secondary Bursts"
        }
    ],
    "DESCRIPTION": "Enhanced BlackCherryCosmos with fireworks overlay. Original cosmos by mojovideotech."
}*/

///////////////////////////////////////////
// BlackCherryCosmos Enhanced + Fireworks
// Original by mojovideotech
// Fireworks & controls added by Claude
//
// Creative Commons Attribution-NonCommercial-ShareAlike 3.0
///////////////////////////////////////////

#ifdef GL_ES
precision mediump float;
#endif

#define iterations 4
#define volsteps 4
#define PI 3.14159265359

// ---- Hash / noise helpers ----

float hash11(float p) {
  p = fract(p * 0.1031);
  p *= p + 33.33;
  p *= p + p;
  return fract(p);
}

float hash21(vec2 p) {
  vec3 p3 = fract(vec3(p.xyx) * 0.1031);
  p3 += dot(p3, p3.yzx + 33.33);
  return fract((p3.x + p3.y) * p3.z);
}

vec3 hash31(float p) {
  vec3 p3 = fract(vec3(p) * vec3(0.1031, 0.1030, 0.0973));
  p3 += dot(p3, p3.yzx + 33.33);
  return fract((p3.xxy + p3.yzz) * p3.zyx);
}

// ---- Firework color palettes ----

vec3 fwPalette(float id, float t, float mode) {
  int m = int(floor(mode + 0.5));
  vec3 c;
  if (m == 0) {
    // Rainbow - each burst a different hue
    float hue = fract(id * 0.618 + 0.1);
    c = 0.5 + 0.5 * cos(6.2832 * (hue + vec3(0.0, 0.33, 0.67)));
  } else if (m == 1) {
    // Christmas red/green/gold
    float sel = fract(id * 3.17);
    if (sel < 0.33)
      c = vec3(1.0, 0.1, 0.1);
    else if (sel < 0.66)
      c = vec3(0.1, 0.9, 0.2);
    else
      c = vec3(1.0, 0.85, 0.2);
  } else if (m == 2) {
    // Patriotic red/white/blue
    float sel = fract(id * 2.73);
    if (sel < 0.33)
      c = vec3(1.0, 0.2, 0.2);
    else if (sel < 0.66)
      c = vec3(0.9, 0.9, 1.0);
    else
      c = vec3(0.2, 0.3, 1.0);
  } else if (m == 3) {
    // Gold/silver
    float sel = fract(id * 1.93);
    if (sel < 0.5)
      c = vec3(1.0, 0.85, 0.3);
    else
      c = vec3(0.8, 0.85, 1.0);
  } else {
    // Custom color from sliders
    c = vec3(fwColorR, fwColorG, fwColorB);
  }
  // Fade to warm tip color near end of life
  c = mix(c, vec3(1.0, 0.4, 0.1), smoothstep(0.5, 1.0, t) * 0.6);
  return c;
}

// ---- Single firework burst ----

vec3 fireworkBurst(vec2 uv, float burstTime, float id, float baseY) {
  vec3 col = vec3(0.0);
  float t = burstTime;
  if (t < 0.0 || t > 1.0)
    return col;

  // Burst center position - seeded by id
  vec3 rnd = hash31(id * 7.13);
  vec2 center = vec2(rnd.x * 1.6 - 0.8, baseY + rnd.y * 0.3);

  float numSparks = floor(fwSparkCount);
  float fade = 1.0 - t;
  fade = pow(fade, 1.5);

  // Launch trail
  if (fwRise && t < 0.15) {
    float riseT = t / 0.15;
    vec2 launchBase = vec2(center.x, -0.6);
    vec2 launchPos = mix(launchBase, center, riseT);
    float trailD = length(uv - launchPos);
    float trail = 0.003 / (trailD + 0.003);
    trail *= (1.0 - riseT);
    col += trail * vec3(1.0, 0.8, 0.5);

    // Rising sparks
    for (float s = 0.0; s < 3.0; s++) {
      float soff = hash11(id * 31.7 + s * 17.3);
      vec2 sparkPos = mix(launchBase, launchPos, soff * riseT);
      sparkPos.x += (hash11(s * 43.1 + id) - 0.5) * 0.02;
      float sd = length(uv - sparkPos);
      col += 0.001 / (sd + 0.002) * vec3(1.0, 0.7, 0.3) * (1.0 - riseT);
    }
  }

  // Explosion sparks
  float explodeT = max(0.0, t - 0.1) / 0.9;
  if (explodeT <= 0.0)
    return col;

  float burstFade = 1.0 - explodeT;
  burstFade = pow(burstFade, 1.2);

  for (float i = 0.0; i < 80.0; i++) {
    if (i >= numSparks)
      break;

    // Spark direction - golden angle distribution
    float angle = i * 2.39996 + id * 5.0;
    float spd2 = 0.5 + 0.5 * hash11(i * 13.7 + id * 3.1);
    spd2 *= fwSpread;

    vec2 dir2 = vec2(cos(angle), sin(angle)) * spd2 * fwSize;

    // Gravity droop
    float grav = fwGravity * explodeT * explodeT * 0.5;

    vec2 sparkPos = center + dir2 * explodeT;
    sparkPos.y -= grav;

    // Trail
    vec2 prevPos = center + dir2 * max(0.0, explodeT - 0.08 * fwTrails);
    prevPos.y -= fwGravity * max(0.0, explodeT - 0.08 * fwTrails) *
                 max(0.0, explodeT - 0.08 * fwTrails) * 0.5;

    float d = length(uv - sparkPos);

    // Flicker
    float flick =
        1.0 - fwFlicker * 0.5 + fwFlicker * 0.5 * sin(i * 37.0 + TIME * 40.0);

    // Glow
    float glow = fwGlowSize / (d + fwGlowSize * 0.5);
    glow *= burstFade * flick;

    // Trail line glow
    if (fwTrails > 0.01) {
      vec2 ab = prevPos - sparkPos;
      float abLen = length(ab);
      if (abLen > 0.001) {
        vec2 ap = uv - sparkPos;
        float tProj = clamp(dot(ap, ab) / dot(ab, ab), 0.0, 1.0);
        vec2 closest = sparkPos + ab * tProj;
        float trailD = length(uv - closest);
        float trailGlow = (fwGlowSize * 0.4) / (trailD + fwGlowSize * 0.6);
        trailGlow *= burstFade * fwTrails * (1.0 - tProj) * 0.5;
        glow += trailGlow;
      }
    }

    vec3 sparkColor = fwPalette(id, explodeT, fwColorMode);

    // Per-spark color variation
    sparkColor *= 0.8 + 0.4 * hash11(i * 7.1 + id);

    col += glow * sparkColor * fwBrightness;
  }

  // Secondary mini bursts
  if (fwSecondary && explodeT > 0.4 && explodeT < 0.85) {
    for (float j = 0.0; j < 3.0; j++) {
      float subT = (explodeT - 0.4 - j * 0.12) / 0.3;
      if (subT < 0.0 || subT > 1.0)
        continue;

      float angle2 = hash11(id * 5.3 + j * 11.7) * 6.2832;
      float dist2 = 0.15 + hash11(id * 3.1 + j * 7.3) * 0.15;
      dist2 *= fwSize * fwSpread;
      vec2 subCenter = center + vec2(cos(angle2), sin(angle2)) * dist2;
      subCenter.y -= fwGravity * explodeT * explodeT * 0.3;

      float subFade = 1.0 - subT;
      subFade *= subFade;

      for (float k = 0.0; k < 8.0; k++) {
        float sa = k * 0.785 + j * 2.0;
        vec2 sd2 = vec2(cos(sa), sin(sa)) * fwSize * 0.2 * subT;
        float dd = length(uv - subCenter - sd2);
        float sg = (fwGlowSize * 0.6) / (dd + fwGlowSize * 0.4);
        sg *= subFade;
        vec3 subCol = fwPalette(id + j * 0.3, subT, fwColorMode) * 0.6;
        col += sg * subCol * fwBrightness * 0.4;
      }
    }
  }

  // Central flash at detonation
  if (explodeT < 0.1) {
    float flash = (1.0 - explodeT / 0.1);
    flash *= flash;
    float fd = length(uv - center);
    col += flash * 0.05 / (fd + 0.02) * vec3(1.0, 0.95, 0.8) * fwBrightness;
  }

  return col;
}

// ---- All fireworks combined ----

vec3 allFireworks(vec2 uv) {
  vec3 col = vec3(0.0);
  float t = TIME * fwSpeed;
  int count = int(floor(fwDensity + 0.5));

  for (int i = 0; i < 8; i++) {
    if (i >= count)
      break;
    float id = float(i);

    // Each firework has its own staggered cycle
    float cycleLen = 2.0 + hash11(id * 4.57) * 1.5;
    float offset = hash11(id * 9.13) * cycleLen;
    float localT = mod(t + offset, cycleLen) / cycleLen;

    float baseY = 0.1 + hash11(id * 2.31) * 0.3;
    col += fireworkBurst(uv, localT, id + floor((t + offset) / cycleLen) * 0.1,
                         baseY);
  }

  return col;
}

// ---- Cosmos nebula field ----

float field(in vec3 p, float fieldStr, int fieldIter) {
  float accum = 0.0, prev = 0.0, tw = 0.0;
  float strength =
      fieldStr + 0.03 * log(1.e-6 + fract(sin(TIME * speed) * 4373.11));
  for (int i = 0; i < 10; ++i) {
    if (i >= fieldIter)
      break;
    float mag = dot(p, p);
    p = abs(p) / mag + vec3(-0.5, -0.8 + 0.1 * sin(TIME * speed * 0.2 + 2.0),
                            -1.1 + 0.3 * cos(TIME * speed * 0.15));
    float w = exp(-float(i) / 7.0);
    accum += w * exp(-strength * pow(abs(mag - prev), 2.3));
    tw += w;
    prev = mag;
  }
  return max(0.0, 5.0 * accum / tw - 0.7);
}

// ---- Main ----

void main() {
  vec2 uv2 = 2.0 * gl_FragCoord.xy / RENDERSIZE.xy - 1.0;

  if (mirrorX)
    uv2.x = abs(uv2.x);
  if (mirrorY)
    uv2.y = abs(uv2.y);

  vec2 uvs = uv2 * RENDERSIZE.xy / max(RENDERSIZE.x, RENDERSIZE.y);
  float time2 = TIME * speed;
  float spd = 0.005 * cos(time2 * 0.02 + 3.1415926 / 4.0);
  float fp = formuparam;
  vec2 uv = uvs;

  float a_xz = rotXZ;
  float a_yz = rotYZ;
  float a_xy = 0.9 + TIME * rotationSpeed;
  mat2 rot_xz = mat2(cos(a_xz), sin(a_xz), -sin(a_xz), cos(a_xz));
  mat2 rot_yz = mat2(cos(a_yz), sin(a_yz), -sin(a_yz), cos(a_yz));
  mat2 rot_xy = mat2(cos(a_xy), sin(a_xy), -sin(a_xy), cos(a_xy));

  float v2 = 1.0;
  float transverseSpeed = zoom * transverseSpeedMult;
  vec3 dir = vec3(uv * zoom, 1.0);
  vec3 from = vec3(0.0, 0.0, 0.0);
  from.x -= 5.0 * (mouse.x - 0.5);
  from.y -= 5.0 * (mouse.y - 0.5);

  vec3 forward = vec3(0.0, 0.0, 1.0);
  from.x += transverseSpeed * cos(0.01 * time2) + 0.001 * time2;
  from.y += transverseSpeed * sin(0.01 * time2) + 0.001 * time2;
  from.z += depthFeel * time2;

  dir.xy *= rot_xy;
  forward.xy *= rot_xy;
  dir.xz *= rot_xz;
  forward.xz *= rot_xz;
  dir.yz *= rot_yz;
  forward.yz *= rot_yz;
  from.xy *= -rot_xy;
  from.xz *= rot_xz;
  from.yz *= rot_yz;

  float zooom = (time2 - 3311.0) * spd;
  from += forward * zooom;
  float sampleShift = mod(zooom, stepsize);
  float zoffset = -sampleShift;
  sampleShift /= stepsize;

  float s = 0.24, t3 = 0.0, s3 = s + stepsize / 2.0;
  vec3 v = vec3(0.0), backCol2 = vec3(0.0);

  int fieldIter = int(fieldIterations);

  for (int r = 0; r < volsteps; r++) {
    vec3 p2 = from + (s + zoffset) * dir;
    vec3 p3 = (from + (s3 + zoffset) * dir) * (1.9 / zoom);
    p2 = abs(vec3(tile) - mod(p2, vec3(tile * 2.0)));
    p3 = abs(vec3(tile) - mod(p3, vec3(tile * 2.0)));
    t3 = field(p3, fieldStrength, fieldIter);

    float pa, a = pa = 0.0;
    for (int i = 0; i < iterations; i++) {
      p2 = abs(p2) / dot(p2, p2) - fp;
      float D = abs(length(p2) - pa);
      if (i > 2) {
        a += i > 7 ? min(12.0, D) : D;
      }
      pa = length(p2);
    }
    a *= a * a;

    float s1 = s + zoffset;
    float fade = pow(distfading, max(0.0, float(r) - sampleShift));
    v += fade;
    if (r == 0)
      fade *= (1.0 - sampleShift);
    if (r == volsteps - 1)
      fade *= sampleShift;
    v += vec3(s1, s1 * s1, s1 * s1 * s1 * s1) * a * brightness * fade;
    backCol2 += mix(0.4, 1.0, v2) *
                vec3(nebulaColorR * t3 * t3 * t3, nebulaColorG * t3 * t3,
                     nebulaColorB * t3) *
                fade;

    s += stepsize;
    s3 += stepsize;
  }

  v = mix(vec3(length(v)), v, saturation);
  vec4 forCol2 = vec4(v * starScale, 1.0);

  backCol2 *= cloudIntensity;
  backCol2.b *= colorShiftB;
  backCol2.r *= colorShiftR;
  backCol2.b = colorMixAmount * mix(backCol2.g, backCol2.b, bgBlendMode);
  backCol2.g = colorShiftG;
  backCol2.bg = mix(backCol2.gb, backCol2.bg,
                    colorMixAmount * (cos(TIME * colorCycleSpeed) + 1.0));

  vec4 finalColor = forCol2 + vec4(backCol2, 1.0);

  // Fireworks overlay (additive blend)
  if (enableFireworks) {
    vec2 fwUV = uv2 * vec2(RENDERSIZE.x / RENDERSIZE.y, 1.0);
    vec3 fw = allFireworks(fwUV);
    finalColor.rgb += fw;
  }

  // Contrast
  finalColor.rgb = (finalColor.rgb - 0.5) * contrast + 0.5;

  // Gamma
  finalColor.rgb = pow(max(finalColor.rgb, vec3(0.0)), vec3(1.0 / gamma));

  // Invert
  if (invertColors)
    finalColor.rgb = 1.0 - finalColor.rgb;

  finalColor.rgb = clamp(finalColor.rgb, 0.0, 1.0);

  gl_FragColor = finalColor;
}