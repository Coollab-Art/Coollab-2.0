/*{
    "DESCRIPTION": "A disc of `color`, `radius` high (a fraction of the height), centered at `x` across, on black",
    "INPUTS": [
        { "NAME": "x", "TYPE": "float", "DEFAULT": 0.5 },
        { "NAME": "radius", "TYPE": "float", "DEFAULT": 0.1 },
        { "NAME": "color", "TYPE": "color", "DEFAULT": [1.0, 1.0, 1.0, 1.0] }
    ]
}*/

void main() {
    vec2 position = gl_FragCoord.xy / RENDERSIZE.y;
    vec2 center = vec2(x * RENDERSIZE.x / RENDERSIZE.y, 0.5);
    float inside = step(distance(position, center), radius);
    gl_FragColor = vec4(color.rgb * inside, 1.0);
}
