/*{
        "DESCRIPTION": "demonstrates the use of long-type inputs as pop-up buttons to display either the red, green, or blue channel of an image",
        "CREDIT": "by zoidberg",
        "ISFVSN": "2.0",
        "CATEGORIES": [
                "TEST-GLSL FX"
        ],
        "INPUTS": [
                {
                        "NAME": "longInputIsPopUpButton",
                        "VALUES": [
                                0,
                                1,
                                2
                        ],
                        "LABELS": [
                                "red",
                                "green",
                                "blue"
                        ],
                        "DEFAULT": 1,
                        "TYPE": "long"
                }
        ]
}*/

void main() {
  if (longInputIsPopUpButton == 0)
    gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0);
  else if (longInputIsPopUpButton == 1)
    gl_FragColor = vec4(0.0, 1.0, 0.0, 1.0);
  else if (longInputIsPopUpButton == 2)
    gl_FragColor = vec4(0.0, 0.0, 1.0, 1.0);
  else
    gl_FragColor = vec4(0.0, 0.0, 0.0, 1.0);
}
