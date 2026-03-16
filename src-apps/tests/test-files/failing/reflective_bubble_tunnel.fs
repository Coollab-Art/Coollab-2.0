/*{
    "CATEGORIES": [
        "Converted by bennoH.",
        "Generator",
        "from Shadertoy",
        "freeVJing License 1.6"
    ],
    "DESCRIPTION": "naga fails to compile the single-argument constructor of mat2 from vec4 // Converted by bennoH. at 06-19-2025 from https://www.shadertoy.com/view/wcyXzV by mrange. CC0: Sorry for the banding\n I wanted to go smaller than before so I left the banding artifacts in\n",
    "IMPORTED": {},
    "INPUTS": [
        {
            "NAME": "speed",
            "TYPE": "float",
            "DEFAULT": 0.5,
            "MIN": -3.2,
            "MAX": 3.2,
            "LABEL": "Tunnel Speed"
        },
        {
            "NAME": "zRotation",
            "TYPE": "float",
            "DEFAULT": 0,
            "MIN": -3.14159,
            "MAX": 3.14159,
            "LABEL": "Z Rotation"
        },
        {
            "NAME": "zoom",
            "TYPE": "float",
            "DEFAULT": 1,
            "MIN": 0.1,
            "MAX": 5,
            "LABEL": "Zoom"
        },
        {
            "NAME": "soomp",
            "TYPE": "float",
            "DEFAULT": 0.6,
            "MIN": 0.2,
            "MAX": 2,
            "LABEL": "Soomp"
        },
        {
            "NAME": "DistK",
            "TYPE": "float",
            "DEFAULT": 0.5,
            "MIN": 0.05,
            "MAX": 1.1,
            "LABEL": "Distance K"
        },
        {
            "NAME": "DistQ",
            "TYPE": "float",
            "DEFAULT": 0.5,
            "MIN": 0.01,
            "MAX": 0.85,
            "LABEL": "Distance Q"
        },
        {
            "NAME": "wobble",
            "TYPE": "float",
            "DEFAULT": 0,
            "MIN": 0,
            "MAX": 4,
            "LABEL": "Tunnel Wobble"
        },
        {
            "NAME": "pulse",
            "TYPE": "float",
            "DEFAULT": 0,
            "MIN": 0,
            "MAX": 3,
            "LABEL": "Beat Pulse"
        },
        {
            "NAME": "colorIntensity",
            "TYPE": "float",
            "DEFAULT": 1,
            "MIN": 0.1,
            "MAX": 5,
            "LABEL": "Color Intensity"
        },
        {
            "NAME": "hueShift",
            "TYPE": "float",
            "DEFAULT": 0,
            "MIN": 0,
            "MAX": 6.28318,
            "LABEL": "Hue Shift"
        },
        {
            "NAME": "brightness",
            "TYPE": "float",
            "DEFAULT": 1,
            "MIN": 0.1,
            "MAX": 3,
            "LABEL": "Brightness"
        },
        {
            "NAME": "contrast",
            "TYPE": "float",
            "DEFAULT": 1.4,
            "MIN": 0.1,
            "MAX": 3,
            "LABEL": "Contrast"
        },
        {
            "NAME": "blueBoost",
            "TYPE": "float",
            "DEFAULT": 1.5,
            "MIN": 0.1,
            "MAX": 3,
            "LABEL": "Blue Boost"
        }
    ]
}*/

// =====================================================================================
// freeVJing License 1.6
// Copyright (c) 2025 bennoH.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software solely for the following permitted uses:
//
// PERMITTED USES:
// - VJ Performances: Use in VJ performances at events of any kind, including
// commercial events
// - Video Art Installations: Use by light and video artists in any artistic
// installation format,
//   including immersive and 360-degree installations
// - Live Visual Arts: Use in live visual performances and artistic
// presentations
//
// PERMITTED MODIFICATIONS:
// - The Software may be modified and extended
// - Modified versions must be distributed under this same license
// - All original credits and annotations in the source code must be preserved
// - Additional credits and annotations may be added
//
// PERMITTED DISTRIBUTION:
// - The Software may be redistributed free of charge only
// - Redistribution must include this license and all original credits
// - Redistribution must be under the same license terms
//
// PROHIBITED USES:
// - Commercial Products: Incorporation into commercial software products or
// packages for sale
// - Video Loop Creation: Creating video loops or pre-rendered content using
// this Software
// - Any commercial use outside of VJ performances and video art installations
//
// This license was developed with support from Claude (Sonnet4) by Anthropic
// PBC This license was developed with support from ChatGPT (GPT-4o omni) by
// OpenAI
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.
//
// This license is specifically designed to support the VJ and video art
// community without allowing further commercial use.
//
// https://github.com/bennoH2025/freeVJing-license/blob/main/README.md
// https://github.com/bennoH2025/freeVJing-license/tree/main
// ===================-===================-====================-========================

// According to Anthropic's design guidelines, the name "Claude"
// is a trademark owned by Anthropic PBC.
// According to OpenAI's design guidelines, the names "OpenAI", "ChatGPT", and
// "GPT" are trademarks owned by OpenAI Inc.
//
// AI version used in this ISF-Shader project: Claude (Sonnet 4).
// Note: This shader was developed in collaboration with Claude (Sonnet 4 free
// version) and was custom-built in several interactive steps under the creative
// guidance of bennoH.

// Credits:
// Credits for the inspiring shadertoy: mrange
// https://www.shadertoy.com/user/mrange/ Credits for the idea and project
// instructions management & supervision: bennoH. 06/16-17/2025 Credits for some
// code creation Claude (Sonnet 4) of Anthropic PBC under guidance and review by
// bennoH. – 06/16/2025 Credits for inputs creation Claude (Sonnet 4) of
// Anthropic PBC under guidance and review by bennoH. – 06/17/2025
//
// Original Shadertoy License:
// CC0 (for the Shadertoy by mrange): Sorry for the banding
// I wanted to go smaller than before so I left the banding artifacts

void main() {
  // Initialize output color to black
  gl_FragColor = vec4(0.0);

  vec3 p;        // Current 3D position in space
  vec4 P;        // Color contribution from current position
  float d = 0.0; // Distance to surface
  float z = 0.0; // Depth along ray

  // Main raymarching loop - use standard for loop
  for (int i = 0; i < 77; i++) {
    // Convert screen coordinates to 3D ray direction
    p = z * normalize(vec3(gl_FragCoord.xy + gl_FragCoord.xy, 0.0) -
                      RENDERSIZE.xyy);

    // Apply zoom
    p.xy /= zoom;

    // Apply Z-rotation to the ray direction
    float cosZ = cos(zRotation);
    float sinZ = sin(zRotation);
    mat2 zRotMatrix = mat2(cosZ, -sinZ, sinZ, cosZ);
    p.xy *= zRotMatrix;

    // Apply wobble effect - makes the tunnel dance!
    if (wobble > 0.0) {
      float wobbleX = sin(TIME * 2.0 + p.z * 0.5) * wobble * 0.3;
      float wobbleY = cos(TIME * 1.7 + p.z * 0.3) * wobble * 0.2;
      p.xy += vec2(wobbleX, wobbleY);
    }

    // Create forward motion through the tunnel and rotation
    p.z -= speed * TIME;
    p.xy *= mat2(cos(p.z + vec4(0, 11, 33, 0)));

    // Generate procedural color based on position
    P = 1.0 + sin(5.0 * p.x + p.z + vec4(2, 1, 0, 2));

    // Apply beat pulse effect - makes colors throb rhythmically
    if (pulse > 0.0) {
      float beatThrob = 1.0 + sin(TIME * 8.0) * pulse * 0.4;
      P *= beatThrob;
    }

    // Calculate distance to nearest surface (spheres in a grid) - using DistK
    // and DistQ parameters
    d = abs(length(fract(p) - DistK) - DistQ) + 1e-3;

    // Add color contribution: brighter when closer to surface
    gl_FragColor += P.w / d * P * colorIntensity;

    // March forward along ray
    z += soomp * d;
  }

  // Tone mapping: simple version instead of tanh
  gl_FragColor = gl_FragColor / 20000.0;
  gl_FragColor = gl_FragColor / (1.0 + gl_FragColor);

  // Apply brightness
  gl_FragColor.rgb *= brightness;

  // Apply contrast
  gl_FragColor.rgb = (gl_FragColor.rgb - 0.5) * contrast + 0.5;

  // Boost blue channel
  gl_FragColor.b *= blueBoost;

  // Apply hue shift
  if (hueShift > 0.0) {
    float cosHue = cos(hueShift);
    float sinHue = sin(hueShift);
    mat3 hueMatrix = mat3(cosHue + (1.0 - cosHue) * 0.299,
                          (1.0 - cosHue) * 0.587 - sinHue * 0.114,
                          (1.0 - cosHue) * 0.114 + sinHue * 0.587,
                          (1.0 - cosHue) * 0.299 + sinHue * 0.114,
                          cosHue + (1.0 - cosHue) * 0.587,
                          (1.0 - cosHue) * 0.114 - sinHue * 0.299,
                          (1.0 - cosHue) * 0.299 - sinHue * 0.587,
                          (1.0 - cosHue) * 0.587 + sinHue * 0.299,
                          cosHue + (1.0 - cosHue) * 0.114);
    gl_FragColor.rgb = hueMatrix * gl_FragColor.rgb;
  }
}