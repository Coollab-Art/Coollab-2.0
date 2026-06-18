mat2 rotate2d(float r) { return mat2(cos(r), sin(r), -sin(r), cos(r)); }

float sdHexagram(in vec2 p, in float r) {
  const vec4 k = vec4(-0.5, 0.8660254038, 0.5773502692, 1.7320508076);
  p = abs(p);
  p -= 2.0 * min(dot(k.xy, p), 0.0) * k.xy;
  p -= 2.0 * min(dot(k.yx, p), 0.0) * k.yx;
  p -= vec2(clamp(p.x, r * k.z, r * k.w), r);
  return length(p) * sign(p.y);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
  vec2 uv =
      vec2(gl_FragCoord.x / iResolution.x, gl_FragCoord.y / iResolution.y);
  uv -= 0.5;
  uv /= vec2(iResolution.y / iResolution.x, 1);
  vec2 rotatedUV = uv * rotate2d(iTime);

  float pattern = ceil(sin(iTime + rotatedUV.y * 100.) / 2.);

  vec3 finalPattern = vec3(pattern, pattern, pattern);

  vec3 finalColour =
      vec3(1, 1, 1) * ceil(-sdHexagram(rotatedUV, sin(iTime * 10.) / 2. + .5));

  vec3 Final = mix(finalColour, finalPattern, finalColour);

  fragColor = vec4(Final, 0);
}