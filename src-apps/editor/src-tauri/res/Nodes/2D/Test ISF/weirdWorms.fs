/*{
    "DESCRIPTION": "Glowing capsules and circles with smooth motion",
    "CREDIT": "ISF Shader",
    "ISFVSN": "2",
    "CATEGORIES": ["Generator"],
    "INPUTS": [
        {
            "NAME": "seed",
            "TYPE": "float",
            "DEFAULT": 0.0,
            "MIN": 0.0,
            "MAX": 100.0
        },
        {
            "NAME": "ballCount",
            "TYPE": "float",
            "DEFAULT": 8.0,
            "MIN": 3.0,
            "MAX": 20.0
        },
        {
            "NAME": "speed",
            "TYPE": "float",
            "DEFAULT": 0.3,
            "MIN": 0.0,
            "MAX": 2.0
        },
        {
            "NAME": "colorShift",
            "TYPE": "float",
            "DEFAULT": 0.3,
            "MIN": 0.0,
            "MAX": 1.0
        },
        {
            "NAME": "trailDecay",
            "TYPE": "float",
            "DEFAULT": 0.96,
            "MIN": 0.9,
            "MAX": 0.98
        },
        {
            "NAME": "backgroundColor",
            "TYPE": "color",
            "DEFAULT": [0.0, 0.0, 0.0, 1.0]
        }
    ],
    "PASSES": [
        {
            "TARGET": "trailBuffer",
            "PERSISTENT": true
        }
    ]
}*/

#define PI 3.14159265359

float hash(float n) {
    return fract(sin(n) * 43758.5453123);
}

vec3 hsv2rgb(vec3 c) {
    vec4 K = vec4(1.0, 2.0 / 3.0, 1.0 / 3.0, 3.0);
    vec3 p = abs(fract(c.xxx + K.xyz) * 6.0 - K.www);
    return c.z * mix(K.xxx, clamp(p - K.xxx, 0.0, 1.0), c.y);
}

float sdCircle(vec2 p, vec2 center, float radius) {
    return length(p - center) - radius;
}

float sdCapsule(vec2 p, vec2 a, vec2 b, float r) {
    vec2 pa = p - a;
    vec2 ba = b - a;
    float h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h) - r;
}

float drawShape(vec2 uv, vec2 center, float radius, float aspect, float isVertical) {
    float d;
    
    if(isVertical > 0.5) {
        vec2 a = center + vec2(0.0, -aspect * radius);
        vec2 b = center + vec2(0.0, aspect * radius);
        d = sdCapsule(uv, a, b, radius);
    } else {
        d = sdCircle(uv, center, radius);
    }
    
    float shape = 1.0 - smoothstep(0.0, 0.005, d);
    return shape;
}

void main() {
    vec2 uv = isf_FragNormCoord;
    vec2 aspect = vec2(RENDERSIZE.x / RENDERSIZE.y, 1.0);
    uv = (uv - 0.5) * aspect + 0.5;
    
    vec4 previousFrame = IMG_NORM_PIXEL(trailBuffer, isf_FragNormCoord);
    vec3 color = previousFrame.rgb * trailDecay;
    
    float baseSize = 0.8 / sqrt(ballCount);
    
    for(float i = 0.0; i < 20.0; i += 1.0) {
        if(i >= ballCount) break;
        
        float seedVal = seed * 12.345 + i * 23.456;
        float phase = hash(seedVal) * PI * 2.0;
        float speedMult = 0.7 + hash(seedVal + 1.0) * 0.6;
        
        float sizeVar = 0.8 + hash(seedVal + 2.0) * 0.4;
        float radius = baseSize * (0.12 + hash(seedVal + 3.0) * 0.08) * sizeVar;
        
        float isVertical = step(0.6, hash(seedVal + 4.0));
        float aspectRatio = 1.5 + hash(seedVal + 5.0) * 1.0;
        
        float movement = sin(TIME * speed * speedMult + phase) * 0.5 + 0.5;
        
        float yRange = 0.7;
        float yCenter = 0.5;
        float yPos = yCenter + (movement - 0.5) * yRange;
        
        float xSpacing = 1.0 / (ballCount + 1.0);
        float xPos = xSpacing * (i + 1.0);
        float xJitter = (hash(seedVal + 6.0) - 0.5) * 0.05;
        xPos += xJitter;
        
        vec2 center = vec2(xPos, yPos);
        
        float hueBase = hash(seedVal + 7.0);
        float hueShift = sin(TIME * 0.15 + phase) * colorShift;
        float hue = fract(hueBase + hueShift);
        
        float colorChoice = hash(seedVal + 8.0);
        float timeShift = TIME * 0.08 + seedVal * 0.5;
        vec3 shapeColor;
        if(colorChoice < 0.4) {
            float h = 0.58 + sin(timeShift) * 0.35;
            shapeColor = hsv2rgb(vec3(h, 0.85, 0.95));
        } else if(colorChoice < 0.7) {
            float h = 0.55 + sin(timeShift * 1.2) * 0.3;
            shapeColor = hsv2rgb(vec3(h, 0.9, 0.98));
        } else {
            float h = 0.85 + sin(timeShift * 0.8) * 0.25;
            shapeColor = hsv2rgb(vec3(h, 0.7, 0.75));
        }
        
        float shape = drawShape(uv, center, radius, aspectRatio, isVertical);
        
        vec2 toCenter = uv - center;
        float gradientAngle = atan(toCenter.y, toCenter.x);
        float gradient = sin(gradientAngle + TIME * 0.2 + seedVal) * 0.3 + 0.7;
        
        color = mix(color, shapeColor * gradient, shape);
    }
    
    gl_FragColor = vec4(color, 1.0);
}