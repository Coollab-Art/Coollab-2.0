/*{
    "ISFVSN": "2.0"
}*/

void main() {
  gl_FragColor =
      (RENDERSIZE == vec2(20, 12)) ? vec4(0, 1, 0, 1.) : vec4(1, 0, 0, 1);
}