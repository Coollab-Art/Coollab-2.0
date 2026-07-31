/*{
    "CATEGORIES": [
        "Converted by bennoH.",
        "Shadertoy"
    ],
    "DESCRIPTION": "Color can be specified as an array of 3 elements instead of 4 // Converted & adaptet for ISF by bennoH. https://www.shadertoy.com/view/McKcWh by 8InfinityTaco8.  a slight yet dynamic variant using noise",
    "IMPORTED": {},
    "INPUTS": [
        {
            "DEFAULT": -2.4,
            "MAX": 20,
            "MIN": -5.6,
            "LABEL": "Van de Flare",
            "NAME": "Flareintens",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.02,
            "MAX": 0.6,
            "MIN": -0.1,
            "LABEL": "X-Power",
            "NAME": "XLength",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.02,
            "MAX": 0.6,
            "MIN": -0.1,
            "LABEL": "Y-Power",
            "NAME": "YLength",
            "TYPE": "float"
        },
        {
            "DEFAULT": -0.0791,
            "MAX": 0.9,
            "MIN": -0.1,
            "LABEL": "diagonal-Power",
            "NAME": "XYLength",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.5,
            "MAX": 11,
            "MIN": 0,
            "LABEL": "X-Puls",
            "NAME": "XPuls",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.5,
            "MAX": 11,
            "MIN": 0,
            "LABEL": "Y-Puls",
            "NAME": "YPuls",
            "TYPE": "float"
        },
        {
            "DEFAULT": 6.302,
            "MAX": 11,
            "MIN": 0,
            "LABEL": "diagonal-A Puls",
            "NAME": "XYAPuls",
            "TYPE": "float"
        },
        {
            "DEFAULT": 5.656,
            "MAX": 11,
            "MIN": 0,
            "LABEL": "diagonal-B Puls",
            "NAME": "XYBPuls",
            "TYPE": "float"
        },
        {
            "DEFAULT": [
                0.94,
                0.6,
                0.3
            ],
            "LABEL": "base Color",
            "NAME": "ColorBase",
            "TYPE": "color"
        },
        {
            "DEFAULT": [
                0.1,
                0.5,
                0.9
            ],
            "LABEL": "stretch Color",
            "NAME": "ColorStretch",
            "TYPE": "color"
        },
        {
            "DEFAULT": [
                0.94,
                0.6,
                0.3
            ],
            "LABEL": "A Color-Store",
            "NAME": "AColorStore",
            "TYPE": "color"
        },
        {
            "DEFAULT": [
                1,
                0.16,
                0.008
            ],
            "LABEL": "B Color Store",
            "NAME": "BColorStore",
            "TYPE": "color"
        },
        {
            "DEFAULT": -0.48,
            "MAX": 0.167,
            "MIN": -0.8,
            "LABEL": "hard/soft Light",
            "NAME": "hardOrSoftLight",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.2,
            "MAX": 5.6,
            "MIN": -3.6,
            "LABEL": "GliterFlicker",
            "NAME": "sFlicker",
            "TYPE": "float"
        },
        {
            "DEFAULT": 3.3,
            "MAX": 11.67,
            "MIN": -2,
            "LABEL": "Move Speed",
            "NAME": "MoveSpeed",
            "TYPE": "float"
        },
        {
            "DEFAULT": 8,
            "MAX": 16.8,
            "MIN": -14.2,
            "LABEL": "Rumba",
            "NAME": "Rumba",
            "TYPE": "float"
        },
        {
            "DEFAULT": 142,
            "MAX": 201.04,
            "MIN": -2.12,
            "LABEL": "Pix de Noise",
            "NAME": "noisPixling",
            "TYPE": "float"
        }
    ]
}*/

// This is just a Fork of "ChristmasStarlight  a sh-adaption by bennoH."

// Credits to "8InfinityTaco8" for the original code at shadertoy:
// https://www.shadertoy.com/view/XlSBz1 by antoineMoPa.  While trying to code
// something else (a tree), I realized I could create snowflakes easily using
// polar coordinates with `floor` and other math functions.\n", Original Name at
// Shadertoy "Stylized Lens Flare Star v1" Comment: I just felt like making an
// effect that i can used in other projects. Uploadet at Shadertroy.com
// 2024-11-17 by 8InfinityTaco8
//
// Credits to bennoH. for the import from shadertoy to ISF, recoding for ISF and
// adding inputs for this isf-shader at 2024-11-21 Importing with the free
// ISF-DesktopEditor from VIDVOX: https://isf.vidvox.net/desktop-editor/ Recodet
// & adaptet in Resolume-Wire by use the ISF-Node and the Texteditor on it
// License: CC BY-NC SA 4.0 for the ISF-Version by bennoH.  set on 2024-11-21

// What does    -non-commercial use-     mean in this license:
//
//    No use at events or partys with more than 150 visitors!
//    No use for creating video-loops for distribution in any form.
//    No integration into sales packages.
//    No videos with use of this shader inside, on youtube or similar's, becous
//    yt do not respect CC Etc, any comercial use is prohibited
//
//    Thanks for respecting

// U can use that solo or to mix it with the Lensflair-ISF
//
//
// I wish everyone a lovely Advent and a cosy winter season,
// with only the best greetings from the mountainous snowy Switzerland
// yours bennoH.

// Noise function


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
float float_0_to_1_from_uint(uint x)
{
    const float UINT_MAX_AS_FLOAT = 4294967295.;
    return float(x) / UINT_MAX_AS_FLOAT;
}
float hash_0_to_1_1D_to_1D(float seed)
{
    return float_0_to_1_from_uint(uint_hash_1D_to_1D(floatBitsToUint(seed)));
}

float hash(float n) { return hash_0_to_1_1D_to_1D(n); }

float noise(float x) {
  float i = floor(x);
  float f = fract(x);
  float u = f * f * (3.0 - (Rumba)*f);
  return mix(hash(i), hash(i + 1.0), u);
}

float noise2D(vec2 p) {
  vec2 i = floor(p);
  vec2 f = fract(p);
  f = f * f * (3.0 - 2.0 * f);

  float a = hash(i.x + i.y * (noisPixling));
  float b = hash(i.x + 1.0 + i.y * 57.0);
  float c = hash(i.x + (i.y + 1.0) * 57.0);
  float d = hash(i.x + 1.0 + (i.y + 1.0) * 57.0);

  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

float getDynamicLength(vec2 uv, float time, float baseLength) {
  float posNoise = noise2D(uv * 2.0 + time);
  float timeNoise = noise(time * 2.0);

  // Reduced dynamic range for more controlled stretching
  float dynamicFactor = mix(0.5, 2.5, posNoise * timeNoise);

  return baseLength * dynamicFactor;
}

vec3 calculateLensFlare(vec2 uv, float flickerIntensity) {
  float flareIntensity = 0.0;
  float eps = (hardOrSoftLight);

  // Adjusted base lengths - made diagonals shorter
  float horizontalLength = (XLength);
  float verticalLength = (YLength);
  float diagonalLength = (XYLength); // Reduced from 0.01

  // Get dynamic lengths with noise
  float time = TIME;
  vec2 stretchUV = uv * 2.0;

  // Calculate dynamic lengths for each direction
  float dynHorizLength =
      getDynamicLength(stretchUV.yx, time * 0.7, horizontalLength);
  float dynVertLength =
      getDynamicLength(stretchUV.xy, time * 0.8, verticalLength);
  float dynDiagLength1 =
      getDynamicLength(stretchUV.xy + stretchUV.yx, time * 0.9, diagonalLength);
  float dynDiagLength2 =
      getDynamicLength(stretchUV.xy - stretchUV.yx, time * 1.1, diagonalLength);

  // Add some pulsing to the lengths
  float pulse = sin(time * 2.0) * 0.5 + 0.5;
  dynHorizLength *= 1.0 + pulse * (XPuls);
  dynVertLength *= 1.0 + pulse * (YPuls);
  // Reduced pulse effect on diagonals
  dynDiagLength1 *= 1.0 + pulse * (XYAPuls);
  dynDiagLength2 *= 1.0 + pulse * (XYBPuls);

  // Create the flare with dynamic lengths
  float horizontalFlare = dynHorizLength / (abs(uv.x) + eps);
  horizontalFlare *= smoothstep(1.0, 0.0, abs(uv.y));

  float verticalFlare = dynVertLength / (abs(uv.y) + eps);
  verticalFlare *= smoothstep(1.0, 0.0, abs(uv.x));

  // Added distance attenuation for diagonal flares
  float diagAttenuation = smoothstep(1.5, 0.0, length(uv));

  float diagonalFlare1 = dynDiagLength1 / (abs(uv.x + uv.y) + eps);
  diagonalFlare1 *= diagAttenuation;

  float diagonalFlare2 = dynDiagLength2 / (abs(uv.x - uv.y) + eps);
  diagonalFlare2 *= diagAttenuation;

  // Add some noise to the flare intensity
  float noisePattern = noise2D(uv * 3.0 + vec2(time * 0.5));

  // Combine flares with noise
  flareIntensity =
      horizontalFlare + verticalFlare + diagonalFlare1 + diagonalFlare2;
  flareIntensity *= mix(0.8, 1.2, noisePattern);

  // Enhanced distance fade with stronger falloff
  float distanceFade = exp(-length(uv) * ((Flareintens) + noisePattern));
  flareIntensity *= distanceFade;

  // Apply flicker
  flareIntensity *= flickerIntensity;

  // Dynamic color based on length
  vec3 baseColor = vec3(ColorBase);
  vec3 stretchColor = vec3(1.0, 0.9, 0.8);
  vec3 flareColor = mix(baseColor, stretchColor, pulse);

  return flareColor * flareIntensity * 0.3;
}

float smoothFlicker(float t) {
  return mix(noise(t * 3.0), noise(t * 6.0), 0.5) * 0.8 + (sFlicker);
}

void main() {

  vec2 uv = (gl_FragCoord.xy * 2. - RENDERSIZE.xy) / RENDERSIZE.y;

  float moveSpeed = (MoveSpeed);
  float moveNoise = noise(TIME);
  uv.x += sin(TIME * moveSpeed) * 0.5 * moveNoise;
  uv.y += cos(TIME * moveSpeed * 0.7) * 0.3 * moveNoise;

  float flickerIntensity = smoothFlicker(TIME);
  vec3 color = calculateLensFlare(uv, flickerIntensity);

  vec3 bgColor = vec3(0.1) + vec3(0.02) * noise2D(uv + TIME * 0.1);
  color += bgColor;

  gl_FragColor = vec4(color, 1.0);
}