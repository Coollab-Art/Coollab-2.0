/*{
    "DESCRIPTION": "A grey ramp from black to four times white, kept in a float buffer",
    "ISFVSN": "2.0",
    "PASSES": [
        {
            "FLOAT": true
        }
    ]
}*/

void main() {
    gl_FragColor = vec4(vec3(4.0 * isf_FragNormCoord.x), 1.0);
}
