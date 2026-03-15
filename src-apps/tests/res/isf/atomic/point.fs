/*{
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "TYPE": "point2D",
            "NAME": "some_point",
            "LABEL": "Some Point",
            "DEFAULT": [50, 30],
            "IDENTITY": [0, 0],
            "MIN": [0, 0],
            "MAX": [128, 96]
        }
    ]
}*/

void main() {
  if (abs(gl_FragCoord.x - some_point.x) < 10.0 &&
      abs(gl_FragCoord.y - some_point.y) < 10.0)
    gl_FragColor = vec4(1, 1, 1, 1);
  else
    gl_FragColor = vec4(0, 0, 0, 1);
}
