/*{
    "DESCRIPTION": "Bloom built as a pyramid. 7 passes walk the bright parts of the image down to a 128th of its size, halving it each time, and 7 more walk it back up, blending each level into the one above. How deep the pyramid goes is what sets how far the glow can reach, and because no pass ever resizes by more than a factor of two it stays smooth however far that is - sampling a tiny level straight back at full size is what puts blocky tent-shaped patches in a bloom.",
    "CATEGORIES": [
        "Glow",
        "Blur"
    ],
    "CREDIT": "Coollab",
    "ISFVSN": "2",
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        },
        {
            "NAME": "threshold",
            "TYPE": "float",
            "DEFAULT": 0.3,
            "MIN": 0,
            "MAX": 1,
            "LABEL": "Threshold"
        },
        {
            "NAME": "softKnee",
            "TYPE": "float",
            "DEFAULT": 0.6,
            "MIN": 0,
            "MAX": 1,
            "LABEL": "Soft Knee"
        },
        {
            "NAME": "intensity",
            "TYPE": "float",
            "DEFAULT": 4.2,
            "MIN": 0,
            "MAX": 8,
            "LABEL": "Intensity"
        },
        {
            "NAME": "spread",
            "TYPE": "float",
            "DEFAULT": 0.88,
            "MIN": 0.3,
            "MAX": 0.98,
            "LABEL": "Spread"
        }
    ],
    "PASSES": [
        {
            "DESCRIPTION": "Keep only the bright parts, at half resolution",
            "TARGET": "down1",
            "FLOAT": true,
            "WIDTH": "max(1.0, floor($WIDTH/2.0))",
            "HEIGHT": "max(1.0, floor($HEIGHT/2.0))"
        },
        {
            "TARGET": "down2",
            "FLOAT": true,
            "WIDTH": "max(1.0, floor($WIDTH/4.0))",
            "HEIGHT": "max(1.0, floor($HEIGHT/4.0))"
        },
        {
            "TARGET": "down3",
            "FLOAT": true,
            "WIDTH": "max(1.0, floor($WIDTH/8.0))",
            "HEIGHT": "max(1.0, floor($HEIGHT/8.0))"
        },
        {
            "TARGET": "down4",
            "FLOAT": true,
            "WIDTH": "max(1.0, floor($WIDTH/16.0))",
            "HEIGHT": "max(1.0, floor($HEIGHT/16.0))"
        },
        {
            "TARGET": "down5",
            "FLOAT": true,
            "WIDTH": "max(1.0, floor($WIDTH/32.0))",
            "HEIGHT": "max(1.0, floor($HEIGHT/32.0))"
        },
        {
            "TARGET": "down6",
            "FLOAT": true,
            "WIDTH": "max(1.0, floor($WIDTH/64.0))",
            "HEIGHT": "max(1.0, floor($HEIGHT/64.0))"
        },
        {
            "TARGET": "down7",
            "FLOAT": true,
            "WIDTH": "max(1.0, floor($WIDTH/128.0))",
            "HEIGHT": "max(1.0, floor($HEIGHT/128.0))"
        },
        {
            "TARGET": "up6",
            "FLOAT": true,
            "WIDTH": "max(1.0, floor($WIDTH/64.0))",
            "HEIGHT": "max(1.0, floor($HEIGHT/64.0))"
        },
        {
            "TARGET": "up5",
            "FLOAT": true,
            "WIDTH": "max(1.0, floor($WIDTH/32.0))",
            "HEIGHT": "max(1.0, floor($HEIGHT/32.0))"
        },
        {
            "TARGET": "up4",
            "FLOAT": true,
            "WIDTH": "max(1.0, floor($WIDTH/16.0))",
            "HEIGHT": "max(1.0, floor($HEIGHT/16.0))"
        },
        {
            "TARGET": "up3",
            "FLOAT": true,
            "WIDTH": "max(1.0, floor($WIDTH/8.0))",
            "HEIGHT": "max(1.0, floor($HEIGHT/8.0))"
        },
        {
            "TARGET": "up2",
            "FLOAT": true,
            "WIDTH": "max(1.0, floor($WIDTH/4.0))",
            "HEIGHT": "max(1.0, floor($HEIGHT/4.0))"
        },
        {
            "TARGET": "up1",
            "FLOAT": true,
            "WIDTH": "max(1.0, floor($WIDTH/2.0))",
            "HEIGHT": "max(1.0, floor($HEIGHT/2.0))"
        },
        {
            "DESCRIPTION": "Screen the finished glow over the original"
        }
    ]
}*/

// Going down: a 3x3 grid of taps, each one sitting between texels so linear
// filtering blends four pixels per fetch. Sampling a 9x9 pixel gaussian for the
// price of 9 lookups, which is what keeps each halving free of aliasing.
const float DOWN_OFFSET = 1.3846153846;
const float DOWN_WEIGHT_CENTER = 0.1508;
const float DOWN_WEIGHT_EDGE = 0.1187;
const float DOWN_WEIGHT_CORNER = 0.0936;

// Coming back up: a 3x3 tent, one texel out. Wider and flatter than the
// gaussian on the way down, on purpose - a tent is what a doubling wants, and
// it leaves no creases along the source texel grid.
const float UP_OFFSET = 1.0;
const float UP_WEIGHT_CENTER = 0.25;
const float UP_WEIGHT_EDGE = 0.125;
const float UP_WEIGHT_CORNER = 0.0625;

// Keeps the part of `color` brighter than `threshold`, easing it in over a knee
// so a pixel hovering around the threshold does not pop.
vec4 isolate_bright_part(vec4 color) {
  float brightness = max(color.r, max(color.g, color.b));
  float knee = threshold * softKnee + 0.0001;
  float soft = clamp(brightness - threshold + knee, 0.0, 2.0 * knee);
  soft = soft * soft / (4.0 * knee);
  float kept = max(soft, brightness - threshold) / max(brightness, 0.0001);
  return vec4(color.rgb * kept, color.a);
}

void main() {
  vec2 uv = isf_FragNormCoord;

  // Bright pass, and the first halving. The four taps land on texel corners of
  // the full-resolution image, averaging each 2x2 block rather than
  // point-sampling it - thresholded edges would alias badly otherwise.
  if (PASSINDEX == 0) {
    vec2 halfTexel = 0.5 / IMG_SIZE(inputImage);
    vec4 sum =
        IMG_NORM_PIXEL(inputImage, uv + vec2(-halfTexel.x, -halfTexel.y)) +
        IMG_NORM_PIXEL(inputImage, uv + vec2(halfTexel.x, -halfTexel.y)) +
        IMG_NORM_PIXEL(inputImage, uv + vec2(-halfTexel.x, halfTexel.y)) +
        IMG_NORM_PIXEL(inputImage, uv + vec2(halfTexel.x, halfTexel.y));
    gl_FragColor = isolate_bright_part(sum / 4.0);
  }

  // ---- Down the pyramid. Each pass blurs the level above it into a target
  // half its size, so the reach doubles every time for the same 9 taps.

  else if (PASSINDEX == 1) {
    vec2 d = DOWN_OFFSET / IMG_SIZE(down1);
    gl_FragColor = IMG_NORM_PIXEL(down1, uv) * DOWN_WEIGHT_CENTER +
                   (IMG_NORM_PIXEL(down1, uv + vec2(-d.x, 0.0)) +
                    IMG_NORM_PIXEL(down1, uv + vec2(d.x, 0.0)) +
                    IMG_NORM_PIXEL(down1, uv + vec2(0.0, -d.y)) +
                    IMG_NORM_PIXEL(down1, uv + vec2(0.0, d.y))) *
                       DOWN_WEIGHT_EDGE +
                   (IMG_NORM_PIXEL(down1, uv + vec2(-d.x, -d.y)) +
                    IMG_NORM_PIXEL(down1, uv + vec2(d.x, -d.y)) +
                    IMG_NORM_PIXEL(down1, uv + vec2(-d.x, d.y)) +
                    IMG_NORM_PIXEL(down1, uv + vec2(d.x, d.y))) *
                       DOWN_WEIGHT_CORNER;
  }

  else if (PASSINDEX == 2) {
    vec2 d = DOWN_OFFSET / IMG_SIZE(down2);
    gl_FragColor = IMG_NORM_PIXEL(down2, uv) * DOWN_WEIGHT_CENTER +
                   (IMG_NORM_PIXEL(down2, uv + vec2(-d.x, 0.0)) +
                    IMG_NORM_PIXEL(down2, uv + vec2(d.x, 0.0)) +
                    IMG_NORM_PIXEL(down2, uv + vec2(0.0, -d.y)) +
                    IMG_NORM_PIXEL(down2, uv + vec2(0.0, d.y))) *
                       DOWN_WEIGHT_EDGE +
                   (IMG_NORM_PIXEL(down2, uv + vec2(-d.x, -d.y)) +
                    IMG_NORM_PIXEL(down2, uv + vec2(d.x, -d.y)) +
                    IMG_NORM_PIXEL(down2, uv + vec2(-d.x, d.y)) +
                    IMG_NORM_PIXEL(down2, uv + vec2(d.x, d.y))) *
                       DOWN_WEIGHT_CORNER;
  }

  else if (PASSINDEX == 3) {
    vec2 d = DOWN_OFFSET / IMG_SIZE(down3);
    gl_FragColor = IMG_NORM_PIXEL(down3, uv) * DOWN_WEIGHT_CENTER +
                   (IMG_NORM_PIXEL(down3, uv + vec2(-d.x, 0.0)) +
                    IMG_NORM_PIXEL(down3, uv + vec2(d.x, 0.0)) +
                    IMG_NORM_PIXEL(down3, uv + vec2(0.0, -d.y)) +
                    IMG_NORM_PIXEL(down3, uv + vec2(0.0, d.y))) *
                       DOWN_WEIGHT_EDGE +
                   (IMG_NORM_PIXEL(down3, uv + vec2(-d.x, -d.y)) +
                    IMG_NORM_PIXEL(down3, uv + vec2(d.x, -d.y)) +
                    IMG_NORM_PIXEL(down3, uv + vec2(-d.x, d.y)) +
                    IMG_NORM_PIXEL(down3, uv + vec2(d.x, d.y))) *
                       DOWN_WEIGHT_CORNER;
  }

  else if (PASSINDEX == 4) {
    vec2 d = DOWN_OFFSET / IMG_SIZE(down4);
    gl_FragColor = IMG_NORM_PIXEL(down4, uv) * DOWN_WEIGHT_CENTER +
                   (IMG_NORM_PIXEL(down4, uv + vec2(-d.x, 0.0)) +
                    IMG_NORM_PIXEL(down4, uv + vec2(d.x, 0.0)) +
                    IMG_NORM_PIXEL(down4, uv + vec2(0.0, -d.y)) +
                    IMG_NORM_PIXEL(down4, uv + vec2(0.0, d.y))) *
                       DOWN_WEIGHT_EDGE +
                   (IMG_NORM_PIXEL(down4, uv + vec2(-d.x, -d.y)) +
                    IMG_NORM_PIXEL(down4, uv + vec2(d.x, -d.y)) +
                    IMG_NORM_PIXEL(down4, uv + vec2(-d.x, d.y)) +
                    IMG_NORM_PIXEL(down4, uv + vec2(d.x, d.y))) *
                       DOWN_WEIGHT_CORNER;
  }

  else if (PASSINDEX == 5) {
    vec2 d = DOWN_OFFSET / IMG_SIZE(down5);
    gl_FragColor = IMG_NORM_PIXEL(down5, uv) * DOWN_WEIGHT_CENTER +
                   (IMG_NORM_PIXEL(down5, uv + vec2(-d.x, 0.0)) +
                    IMG_NORM_PIXEL(down5, uv + vec2(d.x, 0.0)) +
                    IMG_NORM_PIXEL(down5, uv + vec2(0.0, -d.y)) +
                    IMG_NORM_PIXEL(down5, uv + vec2(0.0, d.y))) *
                       DOWN_WEIGHT_EDGE +
                   (IMG_NORM_PIXEL(down5, uv + vec2(-d.x, -d.y)) +
                    IMG_NORM_PIXEL(down5, uv + vec2(d.x, -d.y)) +
                    IMG_NORM_PIXEL(down5, uv + vec2(-d.x, d.y)) +
                    IMG_NORM_PIXEL(down5, uv + vec2(d.x, d.y))) *
                       DOWN_WEIGHT_CORNER;
  }

  else if (PASSINDEX == 6) {
    vec2 d = DOWN_OFFSET / IMG_SIZE(down6);
    gl_FragColor = IMG_NORM_PIXEL(down6, uv) * DOWN_WEIGHT_CENTER +
                   (IMG_NORM_PIXEL(down6, uv + vec2(-d.x, 0.0)) +
                    IMG_NORM_PIXEL(down6, uv + vec2(d.x, 0.0)) +
                    IMG_NORM_PIXEL(down6, uv + vec2(0.0, -d.y)) +
                    IMG_NORM_PIXEL(down6, uv + vec2(0.0, d.y))) *
                       DOWN_WEIGHT_EDGE +
                   (IMG_NORM_PIXEL(down6, uv + vec2(-d.x, -d.y)) +
                    IMG_NORM_PIXEL(down6, uv + vec2(d.x, -d.y)) +
                    IMG_NORM_PIXEL(down6, uv + vec2(-d.x, d.y)) +
                    IMG_NORM_PIXEL(down6, uv + vec2(d.x, d.y))) *
                       DOWN_WEIGHT_CORNER;
  }

  // ---- Back up the pyramid. Each pass doubles the level below it with a tent
  // filter and blends in the same-sized level from the way down. `spread` is
  // that blend: the higher it is, the more of the wide levels survives to the
  // top, and the further the finished glow reaches.

  else if (PASSINDEX == 7) {
    vec2 d = UP_OFFSET / IMG_SIZE(down7);
    vec4 wider = IMG_NORM_PIXEL(down7, uv) * UP_WEIGHT_CENTER +
                 (IMG_NORM_PIXEL(down7, uv + vec2(-d.x, 0.0)) +
                  IMG_NORM_PIXEL(down7, uv + vec2(d.x, 0.0)) +
                  IMG_NORM_PIXEL(down7, uv + vec2(0.0, -d.y)) +
                  IMG_NORM_PIXEL(down7, uv + vec2(0.0, d.y))) *
                     UP_WEIGHT_EDGE +
                 (IMG_NORM_PIXEL(down7, uv + vec2(-d.x, -d.y)) +
                  IMG_NORM_PIXEL(down7, uv + vec2(d.x, -d.y)) +
                  IMG_NORM_PIXEL(down7, uv + vec2(-d.x, d.y)) +
                  IMG_NORM_PIXEL(down7, uv + vec2(d.x, d.y))) *
                     UP_WEIGHT_CORNER;
    gl_FragColor = mix(IMG_NORM_PIXEL(down6, uv), wider, spread);
  }

  else if (PASSINDEX == 8) {
    vec2 d = UP_OFFSET / IMG_SIZE(up6);
    vec4 wider = IMG_NORM_PIXEL(up6, uv) * UP_WEIGHT_CENTER +
                 (IMG_NORM_PIXEL(up6, uv + vec2(-d.x, 0.0)) +
                  IMG_NORM_PIXEL(up6, uv + vec2(d.x, 0.0)) +
                  IMG_NORM_PIXEL(up6, uv + vec2(0.0, -d.y)) +
                  IMG_NORM_PIXEL(up6, uv + vec2(0.0, d.y))) *
                     UP_WEIGHT_EDGE +
                 (IMG_NORM_PIXEL(up6, uv + vec2(-d.x, -d.y)) +
                  IMG_NORM_PIXEL(up6, uv + vec2(d.x, -d.y)) +
                  IMG_NORM_PIXEL(up6, uv + vec2(-d.x, d.y)) +
                  IMG_NORM_PIXEL(up6, uv + vec2(d.x, d.y))) *
                     UP_WEIGHT_CORNER;
    gl_FragColor = mix(IMG_NORM_PIXEL(down5, uv), wider, spread);
  }

  else if (PASSINDEX == 9) {
    vec2 d = UP_OFFSET / IMG_SIZE(up5);
    vec4 wider = IMG_NORM_PIXEL(up5, uv) * UP_WEIGHT_CENTER +
                 (IMG_NORM_PIXEL(up5, uv + vec2(-d.x, 0.0)) +
                  IMG_NORM_PIXEL(up5, uv + vec2(d.x, 0.0)) +
                  IMG_NORM_PIXEL(up5, uv + vec2(0.0, -d.y)) +
                  IMG_NORM_PIXEL(up5, uv + vec2(0.0, d.y))) *
                     UP_WEIGHT_EDGE +
                 (IMG_NORM_PIXEL(up5, uv + vec2(-d.x, -d.y)) +
                  IMG_NORM_PIXEL(up5, uv + vec2(d.x, -d.y)) +
                  IMG_NORM_PIXEL(up5, uv + vec2(-d.x, d.y)) +
                  IMG_NORM_PIXEL(up5, uv + vec2(d.x, d.y))) *
                     UP_WEIGHT_CORNER;
    gl_FragColor = mix(IMG_NORM_PIXEL(down4, uv), wider, spread);
  }

  else if (PASSINDEX == 10) {
    vec2 d = UP_OFFSET / IMG_SIZE(up4);
    vec4 wider = IMG_NORM_PIXEL(up4, uv) * UP_WEIGHT_CENTER +
                 (IMG_NORM_PIXEL(up4, uv + vec2(-d.x, 0.0)) +
                  IMG_NORM_PIXEL(up4, uv + vec2(d.x, 0.0)) +
                  IMG_NORM_PIXEL(up4, uv + vec2(0.0, -d.y)) +
                  IMG_NORM_PIXEL(up4, uv + vec2(0.0, d.y))) *
                     UP_WEIGHT_EDGE +
                 (IMG_NORM_PIXEL(up4, uv + vec2(-d.x, -d.y)) +
                  IMG_NORM_PIXEL(up4, uv + vec2(d.x, -d.y)) +
                  IMG_NORM_PIXEL(up4, uv + vec2(-d.x, d.y)) +
                  IMG_NORM_PIXEL(up4, uv + vec2(d.x, d.y))) *
                     UP_WEIGHT_CORNER;
    gl_FragColor = mix(IMG_NORM_PIXEL(down3, uv), wider, spread);
  }

  else if (PASSINDEX == 11) {
    vec2 d = UP_OFFSET / IMG_SIZE(up3);
    vec4 wider = IMG_NORM_PIXEL(up3, uv) * UP_WEIGHT_CENTER +
                 (IMG_NORM_PIXEL(up3, uv + vec2(-d.x, 0.0)) +
                  IMG_NORM_PIXEL(up3, uv + vec2(d.x, 0.0)) +
                  IMG_NORM_PIXEL(up3, uv + vec2(0.0, -d.y)) +
                  IMG_NORM_PIXEL(up3, uv + vec2(0.0, d.y))) *
                     UP_WEIGHT_EDGE +
                 (IMG_NORM_PIXEL(up3, uv + vec2(-d.x, -d.y)) +
                  IMG_NORM_PIXEL(up3, uv + vec2(d.x, -d.y)) +
                  IMG_NORM_PIXEL(up3, uv + vec2(-d.x, d.y)) +
                  IMG_NORM_PIXEL(up3, uv + vec2(d.x, d.y))) *
                     UP_WEIGHT_CORNER;
    gl_FragColor = mix(IMG_NORM_PIXEL(down2, uv), wider, spread);
  }

  else if (PASSINDEX == 12) {
    vec2 d = UP_OFFSET / IMG_SIZE(up2);
    vec4 wider = IMG_NORM_PIXEL(up2, uv) * UP_WEIGHT_CENTER +
                 (IMG_NORM_PIXEL(up2, uv + vec2(-d.x, 0.0)) +
                  IMG_NORM_PIXEL(up2, uv + vec2(d.x, 0.0)) +
                  IMG_NORM_PIXEL(up2, uv + vec2(0.0, -d.y)) +
                  IMG_NORM_PIXEL(up2, uv + vec2(0.0, d.y))) *
                     UP_WEIGHT_EDGE +
                 (IMG_NORM_PIXEL(up2, uv + vec2(-d.x, -d.y)) +
                  IMG_NORM_PIXEL(up2, uv + vec2(d.x, -d.y)) +
                  IMG_NORM_PIXEL(up2, uv + vec2(-d.x, d.y)) +
                  IMG_NORM_PIXEL(up2, uv + vec2(d.x, d.y))) *
                     UP_WEIGHT_CORNER;
    gl_FragColor = mix(IMG_NORM_PIXEL(down1, uv), wider, spread);
  }

  // One last doubling to full resolution, then screened over the original
  // rather than added: the glow lands on the dark surroundings at full strength
  // while the already-bright shapes keep their own colour. The exponential is
  // what a hard clamp would be at the top end, minus the flat white patch where
  // it clips, so bright cores stay coloured.
  else {
    vec2 d = UP_OFFSET / IMG_SIZE(up1);
    vec3 glow = (IMG_NORM_PIXEL(up1, uv) * UP_WEIGHT_CENTER +
                 (IMG_NORM_PIXEL(up1, uv + vec2(-d.x, 0.0)) +
                  IMG_NORM_PIXEL(up1, uv + vec2(d.x, 0.0)) +
                  IMG_NORM_PIXEL(up1, uv + vec2(0.0, -d.y)) +
                  IMG_NORM_PIXEL(up1, uv + vec2(0.0, d.y))) *
                     UP_WEIGHT_EDGE +
                 (IMG_NORM_PIXEL(up1, uv + vec2(-d.x, -d.y)) +
                  IMG_NORM_PIXEL(up1, uv + vec2(d.x, -d.y)) +
                  IMG_NORM_PIXEL(up1, uv + vec2(-d.x, d.y)) +
                  IMG_NORM_PIXEL(up1, uv + vec2(d.x, d.y))) *
                     UP_WEIGHT_CORNER)
                    .rgb;

    vec3 glowAmount = 1.0 - exp(-glow * intensity);
    vec4 original = IMG_NORM_PIXEL(inputImage, uv);
    gl_FragColor =
        vec4(original.rgb + glowAmount * (1.0 - original.rgb), original.a);
  }
}
