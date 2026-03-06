/*{
        "DESCRIPTION": "Displays the current date and time using the DATE uniform",
        "CREDIT": "Coollab",
        "ISFVSN": "2.0",
        "CATEGORIES": [
                "TEST-GLSL FX"
        ],
        "INPUTS": []
}*/

// 3x5 bitmap font encoded as floats.
// Bit index = row * 3 + col, row 0 = bottom.
float bitmap(float d) {
        if (d < 0.5) return 31599.0; // 0
        if (d < 1.5) return 9362.0;  // 1
        if (d < 2.5) return 29671.0; // 2
        if (d < 3.5) return 29647.0; // 3
        if (d < 4.5) return 23497.0; // 4
        if (d < 5.5) return 31183.0; // 5
        if (d < 6.5) return 31215.0; // 6
        if (d < 7.5) return 29257.0; // 7
        if (d < 8.5) return 31727.0; // 8
        if (d < 9.5) return 31695.0; // 9
        if (d < 10.5) return 1040.0; // colon
        return 4772.0;               // slash
}

float pixel(float d, float col, float row) {
        float flipped_col = 2.0 - col;
        return mod(floor(bitmap(d) / exp2(row * 3.0 + flipped_col)), 2.0);
}

// Character slot for "DD/MM/YYYY" (10 chars)
float dateCharAt(float i) {
        float day = DATE.z;
        float month = DATE.y;
        float year = DATE.x;

        if (i < 0.5) return floor(day / 10.0);
        if (i < 1.5) return mod(floor(day), 10.0);
        if (i < 2.5) return 11.0;
        if (i < 3.5) return floor(month / 10.0);
        if (i < 4.5) return mod(floor(month), 10.0);
        if (i < 5.5) return 11.0;
        if (i < 6.5) return mod(floor(year / 1000.0), 10.0);
        if (i < 7.5) return mod(floor(year / 100.0), 10.0);
        if (i < 8.5) return mod(floor(year / 10.0), 10.0);
        return mod(floor(year), 10.0);
}

// Character slot for "HH:MM:SS" (8 chars)
float timeCharAt(float i) {
        float s = floor(DATE.w);
        float hours = floor(s / 3600.0);
        float minutes = floor(mod(s, 3600.0) / 60.0);
        float secs = floor(mod(s, 60.0));

        if (i < 0.5) return floor(hours / 10.0);
        if (i < 1.5) return mod(floor(hours), 10.0);
        if (i < 2.5) return 10.0;
        if (i < 3.5) return floor(minutes / 10.0);
        if (i < 4.5) return mod(floor(minutes), 10.0);
        if (i < 5.5) return 10.0;
        if (i < 6.5) return floor(secs / 10.0);
        return mod(floor(secs), 10.0);
}

void main() {
        vec2 uv = isf_FragNormCoord;
        vec3 color = vec3(0.05);

        float char_w = 3.0;
        float cell = char_w + 1.0; // 3px glyph + 1px gap
        float line_h = 5.0;
        float line_gap = 2.0;

        // Date line (DD/MM/YYYY) is 10 chars wide = 39 grid units (widest)
        // Time line (HH:MM:SS) is 8 chars wide = 31 grid units
        float date_chars = 10.0;
        float time_chars = 8.0;
        float grid_w = date_chars * cell - 1.0; // 39
        float grid_h = line_h * 2.0 + line_gap; // 12

        // Map UV to grid coordinates, centered, with square pixels
        float scale = 0.6;
        float aspect = RENDERSIZE.x / RENDERSIZE.y;
        vec2 grid = vec2(
                (uv.x - 0.5) * grid_w / scale + grid_w * 0.5,
                (uv.y - 0.5) * grid_w / (aspect * scale) + grid_h * 0.5
        );

        if (grid.x >= 0.0 && grid.x < grid_w && grid.y >= 0.0 && grid.y < grid_h) {
                float row_in_grid = floor(grid.y);

                // Bottom line: time (rows 0-4)
                if (row_in_grid < line_h) {
                        float time_w = time_chars * cell - 1.0;
                        float time_offset = (grid_w - time_w) * 0.5; // center within wider grid
                        float local_x = grid.x - time_offset;

                        if (local_x >= 0.0 && local_x < time_w) {
                                float col_in_text = floor(local_x);
                                float char_idx = floor(col_in_text / cell);
                                float col_in_char = floor(mod(col_in_text, cell));

                                if (col_in_char < char_w && char_idx < time_chars) {
                                        float d = timeCharAt(char_idx);
                                        float lit = pixel(d, col_in_char, row_in_grid);
                                        color = mix(color, vec3(0.0, 1.0, 0.5), lit);
                                }
                        }
                }

                // Top line: date (rows 7-11)
                if (row_in_grid >= line_h + line_gap) {
                        float row = row_in_grid - line_h - line_gap;
                        float col_in_text = floor(grid.x);
                        float char_idx = floor(col_in_text / cell);
                        float col_in_char = floor(mod(col_in_text, cell));

                        if (col_in_char < char_w && char_idx < date_chars) {
                                float d = dateCharAt(char_idx);
                                float lit = pixel(d, col_in_char, row);
                                color = mix(color, vec3(0.0, 1.0, 0.5), lit);
                        }
                }
        }

        gl_FragColor = vec4(color, 1.0);
}
