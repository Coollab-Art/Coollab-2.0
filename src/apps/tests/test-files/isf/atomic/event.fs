/*{
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "TYPE": "event",
            "NAME": "some_event",
            "LABEL": "Some Event"
        }
    ]
}*/

void main() { gl_FragColor = some_event ? vec4(0, 1, 0, 1) : vec4(1, 0, 0, 1); }
