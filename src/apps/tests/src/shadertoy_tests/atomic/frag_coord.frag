void mainImage(out vec4 fragColor, in vec2 fragCoord) {
  fragColor = vec4(fragCoord / vec2(1920, 1080), 0, 1);
}