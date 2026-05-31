/*{
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "NAME": "add",
            "TYPE": "float",
            "MIN": -0.0001,
            "MAX": 0.0001,
            "DEFAULT": 0
        }
    ],
    "IMPORTED": {
        "importedImage": {
            "PATH": "../../test-images/isf_test_image.png"
        }
    }
}*/

void main() {
  gl_FragColor = vec4(
      fract(vec3(add) + vec3(IMG_SIZE(importedImage) / vec2(1920, 1080), 1.)),
      1.);
}
