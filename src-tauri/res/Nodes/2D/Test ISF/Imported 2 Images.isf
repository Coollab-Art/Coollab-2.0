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
        "PATH": "./Gradient.tiff"
    },
    "importedImage2": {
        "PATH": "../testpattern-1.png"
    }
}
}*/

void main() {
  gl_FragColor = (IMG_NORM_PIXEL(importedImage, isf_FragNormCoord) +
                  IMG_NORM_PIXEL(importedImage2, isf_FragNormCoord)) /
                 2.0;
}
