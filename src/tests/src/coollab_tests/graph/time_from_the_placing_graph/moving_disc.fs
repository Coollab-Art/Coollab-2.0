/*{
    "DESCRIPTION": "A white disc moving right as `t` (seconds) grows: centered 0.2 across at 0, 0.8 at 1, on black",
    "INPUTS": [
        { "NAME": "t", "TYPE": "float", "DEFAULT": 0.0 }
    ]
}*/

void main() {
    vec2 position = gl_FragCoord.xy / RENDERSIZE.y;
    float across = 0.2 + 0.6 * t;
    vec2 center = vec2(across * RENDERSIZE.x / RENDERSIZE.y, 0.5);
    float inside = step(distance(position, center), 0.15);
    gl_FragColor = vec4(vec3(inside), 1.0);
}
