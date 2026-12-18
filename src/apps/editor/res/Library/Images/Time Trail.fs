/*{
    "DESCRIPTION": "",
    "CREDIT": "javelfraise",
    "CATEGORIES": [
        "Feedback"
    ],
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        },
        {
            "NAME": "amount",
            "LABEL": "Amount",
            "TYPE": "float",
            "DEFAULT":1.0,
            "MIN": 0,
            "MAX":1
        }
        
    ],
    "PASSES": [
        {
            "TARGET": "lastData",
            "persistent": true
        }
    ]
}*/

void main() {
  vec2 uv = isf_FragNormCoord;
  vec4 prev_color = IMG_NORM_PIXEL(lastData,uv);
  vec4 current_color =  IMG_NORM_PIXEL(inputImage,uv);
  gl_FragColor = mix(prev_color,current_color,amount);
}
