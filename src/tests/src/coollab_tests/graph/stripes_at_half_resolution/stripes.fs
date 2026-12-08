/*{
    "DESCRIPTION": "Measures its render size: stripes a fixed number of its pixels wide // White and black vertical stripes, 8 pixels each",
    "ISFVSN": "2.0"
}*/

void main() {
    float stripe = mod(floor(gl_FragCoord.x / 8.0), 2.0);
    gl_FragColor = vec4(vec3(stripe), 1.0);
}
