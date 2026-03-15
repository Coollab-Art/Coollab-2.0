/*{
    "ISFVSN": "2.0",
    "IMPORTED": {
        "importedImage": {
            "PATH": "../test_image.png"
        }
    }
}*/
void main() {
    gl_FragColor = IMG_NORM_THIS_PIXEL(importedImage);
}
