/*{
    "ISFVSN": "2.0",
    "IMPORTED": {
        "importedImage": {
            "PATH": "../../test-images/isf_test_image.png"
        },
        "importedImage2": {
            "PATH": "gradient.tiff"
        }
    }
}*/

void main() {
  gl_FragColor = (IMG_NORM_THIS_PIXEL(importedImage) +
                  IMG_NORM_THIS_PIXEL(importedImage2)) /
                 2.0;
}
