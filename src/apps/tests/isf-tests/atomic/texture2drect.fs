/*{
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "TYPE": "image",
            "NAME": "inputImage"
        }
    ]
}*/

// texture2DRect samples by pixel coordinates, same as IMG_PIXEL. This must render
// identically to img_pixel.fs (both resolve to _coollab_img_pixel_inputImage).
void main() { gl_FragColor = texture2DRect(inputImage, gl_FragCoord.xy); }
