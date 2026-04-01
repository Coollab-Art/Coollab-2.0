/*{
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "TYPE": "long",
            "NAME": "some_long",
            "LABEL": "Some Long",
            "VALUES": [
                2,
                -1,
                1,
                2,
                0
            ],
            "LABELS": [
                "red",
                "green",
                "blue",
                "red again",
                "green"
            ],
            "DEFAULT": 1,
            "IDENTITY": 0
        }
    ]
}*/

void main() {
  if (some_long == 2)
    gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0);
  else if (some_long == -1)
    gl_FragColor = vec4(0.0, 1.0, 0.0, 1.0);
  else if (some_long == 1)
    gl_FragColor = vec4(0.0, 0.0, 1.0, 1.0);
  else if (some_long == 0)
    gl_FragColor = vec4(0.0, 1.0, 0.4, 1.0);
  else
    gl_FragColor = vec4(0.5, 0.5, 0.5, 1.0);
}
