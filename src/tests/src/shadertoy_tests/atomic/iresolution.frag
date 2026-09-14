void mainImage(out vec4 fragColor, in vec2 fragCoord) {
  fragColor = vec4(gl_FragCoord.xy / iResolution, 0, 1);
}