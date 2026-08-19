/*{
    "ISFVSN": "2.0",
    "DESCRIPTION": "Make sure (0, 0) is in the bottom-left of the image"
}*/

void main() {
  vec2 uv = gl_FragCoord.xy / vec2(128.0, 96.0);
  gl_FragColor = vec4(fract(uv * 2.0), 0., 1.);
}