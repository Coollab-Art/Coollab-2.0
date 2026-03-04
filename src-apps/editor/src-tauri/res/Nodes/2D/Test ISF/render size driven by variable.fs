/*{
"INPUTS": [
    {
        "NAME": "render_size",
        "LABEL": "Render Size",
        "TYPE": "float",
        "MIN": 0,
        "MAX": 1000,
        "DEFAULT": 2
    }
],
"IMPORTED": {
    "importedImage": {
        "PATH": "../testpattern-1.png"
    }
},
"CATEGORIES":[],
"PASSES":[
    {
        "WIDTH": "$render_size",
        "HEIGHT": "$render_size*2"
    }
]
}*/

void main() { gl_FragColor = IMG_NORM_PIXEL(importedImage, isf_FragNormCoord); }
