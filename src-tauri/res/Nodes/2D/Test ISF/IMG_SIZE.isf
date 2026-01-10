/*{
"DESCRIPTION": "demonstrates the use of multiple image-type inputs",
"CREDIT": "by zoidberg",
"ISFVSN": "2.0",
"CATEGORIES": [
    "TEST-GLSL FX"
],
"INPUTS": [
    {
        "NAME":"add",
        "TYPE": "float",
        "MIN": -0.0001,
        "MAX": 0.0001,
        "DEFAULT": 0.0
    }
],
"IMPORTED": {
    "importedImage": {
        "PATH": "../testpattern-1.png"
    }
}
}*/

void main() {
  gl_FragColor = vec4(
      fract(vec3(add) + vec3(IMG_SIZE(importedImage) / vec2(1000, 562), 1.)),
      1.);
}
