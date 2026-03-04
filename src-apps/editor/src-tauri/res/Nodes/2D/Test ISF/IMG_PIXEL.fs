/*{
"DESCRIPTION": "demonstrates the use of multiple image-type inputs",
"CREDIT": "by zoidberg",
"ISFVSN": "2.0",
"CATEGORIES": [
    "TEST-GLSL FX"
],
"INPUTS": [
],
"IMPORTED": {
    "importedImage": {
        "PATH": "../testpattern-1.png"
    }
}
}*/

void main() { gl_FragColor = IMG_PIXEL(importedImage, gl_FragCoord.xy); }
