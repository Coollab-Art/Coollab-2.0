/*{
    "DESCRIPTION": "A single-pass ISF read as a function // Two by two tiles, each a red-green ramp of its coordinates, as blue as its input says",
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "NAME": "blue",
            "TYPE": "float",
            "DEFAULT": 0.5
        }
    ]
}*/

void main() {
    vec2 uv = gl_FragCoord.xy / RENDERSIZE;
    gl_FragColor = vec4(fract(uv * 2.0), blue, 1.0);
}
