/*{
    "DESCRIPTION": "A gradient drawn on the quad its vertex shader shrinks toward the image's centre by Inset, as `vertex_manipulator` moves its corners.",
    "INPUTS": [
        {
            "NAME": "inset",
            "LABEL": "Inset",
            "TYPE": "float",
            "DEFAULT": 0.0,
            "MIN": 0.0,
            "MAX": 1.0
        }
    ],
    "ISFVSN": "2"
}*/

void main() {
    gl_FragColor = vec4(isf_FragNormCoord, 0.5, 1.0);
}
