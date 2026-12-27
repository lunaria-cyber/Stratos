// The monitor everything is shown on. Drawn last, over the whole window.
uniform vec2 u_origin;
uniform vec2 u_size;
uniform float u_scale;
uniform float u_time;
uniform float u_glitch;
out vec4 color;

float hash2(vec2 p) { return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453); }

void main() {
    vec2 px = gl_FragCoord.xy - u_origin;
    vec2 v = px / (u_size * u_scale);
    float line = 0.5 + 0.5 * cos(px.y * 6.2831853 / max(3.0, 3.0 * u_scale));
    float dark = 0.08 * line;
    vec2 q = v - 0.5;
    dark += 0.36 * smoothstep(0.46, 0.95, length(q * vec2(1.0, 0.92)) * 1.18);

    float light = 0.0;
    float band = fract(v.y + u_time * 0.055);
    light += 0.018 * smoothstep(0.0, 0.10, band) * smoothstep(0.13, 0.11, band);
    // Kept faint on purpose: strong flicker can make people ill.
    light += 0.006 * sin(u_time * 47.0) + 0.006;
    float tear = step(0.90, hash2(vec2(floor(v.y * 46.0), floor(u_time * 24.0)))) * u_glitch;
    light += tear * 0.10;
    color = vec4(vec3(light), clamp(dark, 0.0, 0.6));
}
