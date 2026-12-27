// The room behind everything: a corridor or a game's artwork, seen through
// two steel blast doors.
uniform vec2 u_origin;
uniform vec2 u_size;      // points
uniform float u_scale;    // pixels per point
uniform float u_time;
uniform vec2 u_mouse;     // -1..1
uniform float u_left;     // where the left door ends, points
uniform float u_right;    // where the right door begins, points
uniform float u_progress; // -1 when nothing is being installed
uniform float u_alarm;
uniform float u_zoom;
uniform float u_shake;
uniform float u_seed;
uniform float u_office;    // 1 behind the settings and publish pages
uniform vec2 u_cover_size; // 0 when there is no artwork
uniform sampler2D u_cover;
out vec4 color;

float hash(float n) { return fract(sin(n * 91.3458 + 4.17) * 47453.5453); }
float hash2(vec2 p) { return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453); }
float noise(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash2(i), hash2(i + vec2(1, 0)), f.x), mix(hash2(i + vec2(0, 1)), hash2(i + vec2(1, 1)), f.x), f.y);
}
float box(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

const vec3 RED = vec3(0.90, 0.055, 0.08);
const vec3 LAMP = vec3(1.0, 0.97, 0.91);

float tube(float cell) {
    // Most lights are steady. A few are failing, slowly and faintly.
    float broken = step(0.82, hash(cell + u_seed));
    float flick = 0.72 + 0.28 * noise(vec2(u_time * 5.0, cell * 7.0));
    return mix(1.0, flick, broken);
}

vec3 corridor(vec2 q) {
    q += u_mouse * vec2(0.035, -0.025);
    vec3 rd = normalize(vec3(q, 0.95));
    float w = 1.55, h = 0.92;
    float tx = w / max(abs(rd.x), 1e-4), ty = h / max(abs(rd.y), 1e-4);
    bool side = tx < ty;
    float t = min(tx, ty);
    vec3 p = rd * t;
    p.z += u_time * 0.22 + u_seed * 13.0 + u_zoom * 3.0;

    float period = 3.2;
    float cell = floor(p.z / period);
    float f = fract(p.z / period);
    float on = tube(cell);
    float wash = (0.30 + 0.70 * exp(-pow((f - 0.42) * 2.6, 2.0))) * on;

    // Deep ribs between sections give the walls some weight.
    float rib = smoothstep(0.0, 0.015, f) * smoothstep(0.075, 0.055, f);
    float seam = smoothstep(0.012, 0.0, abs(fract(p.z / (period * 0.25)) - 0.5) - 0.485);

    vec3 c;
    if (side) {
        float y = p.y / h;
        c = vec3(0.155, 0.16, 0.17) * (0.65 + 0.35 * noise(p.zy * vec2(2.0, 30.0)));
        c *= wash * (0.55 + 0.6 * smoothstep(-1.0, 1.0, y));
        c *= 1.0 - 0.55 * seam;
        c *= 1.0 - 0.45 * smoothstep(0.02, 0.0, abs(y - 0.42)) - 0.45 * smoothstep(0.02, 0.0, abs(y + 0.36));
        float band = smoothstep(0.075, 0.06, abs(y + 0.12));
        c = mix(c, RED * 0.62 * (0.35 + wash), band * 0.92);
        c = mix(c, vec3(0.016), rib);
    } else if (rd.y > 0.0) {
        c = vec3(0.05) * wash;
        c = mix(c, vec3(0.012), rib);
        float strip = smoothstep(0.02, 0.0, abs(p.x) - 0.26) * smoothstep(0.02, 0.0, abs(f - 0.42) - 0.27);
        c += LAMP * strip * on * 1.5;
        c += LAMP * 0.10 * exp(-abs(p.x) * 2.2) * wash;
        float pipe = smoothstep(0.07, 0.03, abs(abs(p.x) - 1.1));
        c += vec3(0.05) * pipe * wash;
    } else {
        c = vec3(0.045, 0.047, 0.05) * (0.7 + 0.3 * noise(p.xz * 9.0)) * wash;
        float gloss = exp(-pow(p.x * 1.7, 2.0)) * exp(-pow((f - 0.42) * 3.0, 2.0)) * on;
        c += LAMP * gloss * (0.30 + 0.12 * noise(p.xz * vec2(16.0, 2.5)));
        float edge = smoothstep(0.03, 0.0, abs(abs(p.x) - 1.12) - 0.05);
        float dash = step(0.5, fract(p.z * 1.6 + p.x * 1.6 * sign(p.x)));
        c = mix(c, mix(vec3(0.01), vec3(0.42, 0.41, 0.39) * wash, dash), edge * 0.8);
        c = mix(c, vec3(0.012), rib * 0.7);
    }
    float fog = 1.0 - exp(-t * 0.105);
    vec3 far = mix(vec3(0.06, 0.062, 0.068), RED * 0.35, 0.35 + 0.5 * u_alarm);
    c = mix(c, far, fog);
    c += RED * u_alarm * 0.35 * pow(0.5 + 0.5 * sin(u_time * 5.0 - t * 0.7), 6.0) * exp(-t * 0.08);
    return c;
}

vec3 chamber(vec2 p) {
    vec2 q = (p - u_size * 0.5) / u_size.y * 2.0;
    q.y = -q.y;
    if (u_cover_size.x < 1.0) return corridor(q - vec2(mix(0.42, 0.62 - u_size.x / u_size.y, u_office), 0.0));
    float zoom = 1.07 + 0.02 * sin(u_time * 0.21) + u_zoom * 0.35;
    float fit = max(u_size.x / u_cover_size.x, u_size.y / u_cover_size.y) * zoom;
    vec2 uv = (p - u_size * 0.5) / (u_cover_size * fit) + 0.5;
    uv += u_mouse * vec2(0.010, 0.008) + vec2(0.006 * sin(u_time * 0.17), 0.0);
    float split = (0.0009 + 0.012 * u_zoom + 0.004 * u_shake) * (uv.x - 0.5) * 2.0;
    vec3 c = vec3(texture(u_cover, uv + vec2(split, 0)).r, texture(u_cover, uv).g, texture(u_cover, uv - vec2(split, 0)).b);
    // Thick observation glass: a slow reflection slides across it.
    float glare = sin((p.x + p.y * 0.55) / u_size.y * 3.1 - u_time * 0.12);
    c += vec3(0.055) * smoothstep(0.88, 1.0, glare) + vec3(0.03) * smoothstep(0.7, 0.72, glare) * smoothstep(0.80, 0.78, glare);
    return c;
}

// The two halves interlock in an S-shaped step.
float notch(float y) {
    float v = y / u_size.y;
    return 34.0 * (smoothstep(0.30, 0.36, v) - smoothstep(0.58, 0.64, v));
}

float height(vec2 d) {
    // d.x: distance in from the door's edge. d.y: down the screen.
    float h = 6.0 * smoothstep(0.0, 9.0, d.x);
    h -= 3.5 * smoothstep(74.0, 78.0, d.x) * smoothstep(118.0, 114.0, d.x);
    vec2 cell = vec2(300.0, u_size.y / 2.6);
    vec2 g = vec2(d.x - 132.0, d.y + 40.0);
    if (g.x > 0.0) {
        vec2 c = (fract(g / cell) - 0.5) * cell;
        float s = box(c, cell * 0.5 - 13.0, 20.0);
        h -= 5.0 * smoothstep(5.0, -5.0, s);
        float inner = box(c, cell * 0.5 - 46.0, 10.0);
        h += 4.0 * smoothstep(4.0, -4.0, inner);
        float brace = abs(c.x * cell.y + c.y * cell.x) / length(cell);
        h += 3.0 * smoothstep(17.0, 12.0, brace) * smoothstep(0.0, -8.0, inner);
        vec2 b = abs(c) - (cell * 0.5 - 30.0);
        h += 4.0 * smoothstep(7.0, 3.0, length(b));
    }
    return h;
}

vec3 door(vec2 d, vec2 p, float side) {
    float e = 1.2;
    float h = height(d);
    vec2 grad = vec2(height(d + vec2(e, 0)) - h, height(d + vec2(0, e)) - h) / e;
    vec3 n = normalize(vec3(-grad.x * side, -grad.y, 1.6));

    float brushed = noise(vec2(d.x * 0.035, d.y * 1.7)) * 0.6 + noise(vec2(d.x * 0.3, d.y * 6.0)) * 0.4;
    float grime = noise(d * 0.012 + side * 9.0) * noise(d * 0.05);
    vec3 base = vec3(0.175, 0.182, 0.195) * (0.72 + 0.42 * brushed) * (1.0 - 0.5 * grime);

    // Red and black warning stripes along the edge, worn at the corners.
    float strip = smoothstep(17.0, 18.0, d.x) * smoothstep(69.0, 68.0, d.x);
    float slash = smoothstep(-0.04, 0.04, sin((d.x + d.y * side) * 0.098));
    float worn = smoothstep(0.62, 0.72, noise(d * 0.16) * 0.6 + noise(d * 0.6) * 0.4);
    base = mix(base, mix(vec3(0.014), RED * 0.52, slash) * (0.85 + 0.2 * brushed), strip * (1.0 - 0.75 * worn));

    vec3 key = normalize(vec3(-0.25 + u_mouse.x * 0.5, 0.9 - u_mouse.y * 0.3, 0.75));
    key.y = -key.y;
    float diff = max(dot(n, key), 0.0);
    float spec = pow(max(dot(reflect(-key, n), vec3(0, 0, 1)), 0.0), 18.0);
    vec3 c = base * (0.32 + 1.25 * diff) + LAMP * spec * 0.16;

    // Light spilling out of the opening catches the edge.
    float spill = exp(-d.x / 34.0) * clamp((u_right - u_left) / 160.0, 0.0, 1.0);
    c += LAMP * spill * (0.05 + 0.25 * max(-n.x * side, 0.0));
    c += RED * u_alarm * (0.25 + 0.75 * pow(0.5 + 0.5 * sin(u_time * 5.0 + side), 3.0)) * (0.10 + 0.55 * max(n.x * side, 0.0) + spec * 0.5);

    // A column of lamps that fills from the floor as a game installs.
    vec2 l = vec2(d.x - 96.0, mod(d.y, 30.0) - 15.0);
    float row = 1.0 - (floor(d.y / 30.0) + 0.5) * 30.0 / u_size.y;
    float lamp = box(l, vec2(11.0, 4.5), 2.0);
    float lit = u_progress < 0.0 ? 0.0 : step(row, u_progress);
    float head = u_progress < 0.0 ? 0.0 : smoothstep(0.05, 0.0, abs(row - u_progress)) * (0.6 + 0.4 * sin(u_time * 9.0));
    vec3 glow = mix(RED * (u_progress < 0.0 ? 0.55 : 0.22), LAMP, max(lit, head));
    c = mix(c, glow, smoothstep(1.0, -1.0, lamp));
    c += glow * exp(-max(lamp, 0.0) / 7.0) * (0.14 + 0.22 * lit);

    c *= smoothstep(-1.0, 2.0, d.x);
    return c;
}

float dust(vec2 p, float size, float speed) {
    vec2 g = p / size + vec2(u_time * speed, u_time * speed * -0.35);
    vec2 i = floor(g), f = fract(g) - 0.5;
    vec2 o = vec2(hash2(i) - 0.5, hash2(i + 9.1) - 0.5) * 0.7;
    float r = 0.012 + 0.02 * hash2(i + 3.3);
    return smoothstep(r, 0.0, length(f - o)) * step(0.55, hash2(i + 5.5)) * (0.5 + 0.5 * sin(u_time * 0.7 + 40.0 * hash2(i)));
}

void main() {
    vec2 p = (gl_FragCoord.xy - u_origin) / u_scale;
    p.y = u_size.y - p.y;
    p += u_shake * 5.0 * vec2(sin(u_time * 91.0), cos(u_time * 77.0));

    float n = notch(p.y);
    float into_left = u_left + n - p.x;
    float into_right = p.x - (u_right + n);
    vec3 c;
    if (into_left > 0.0) {
        c = door(vec2(into_left, p.y), p, -1.0);
    } else if (into_right > 0.0) {
        c = door(vec2(into_right, p.y), p, 1.0);
    } else {
        c = chamber(p);
        // The doors stand in front of the room, so they shade it.
        c *= 0.25 + 0.75 * smoothstep(0.0, 70.0, -into_left);
        c *= 0.35 + 0.65 * smoothstep(0.0, 45.0, -into_right);
    }

    // A warning beacon swings its beam across the room.
    if (u_alarm > 0.001) {
        vec2 b = p - vec2(u_size.x * 0.62, -30.0);
        float a = atan(b.x, b.y) - 1.25 * sin(u_time * 2.1);
        float beam = pow(max(cos(a), 0.0), 26.0) * exp(-length(b) / 900.0);
        c += RED * beam * 0.55 * u_alarm;
    }
    c += LAMP * (dust(p, 90.0, 0.10) * 0.35 + dust(p + 40.0, 150.0, 0.06) * 0.5) * 0.6;

    // Ground for the words: dark at the left, the top and the bottom.
    vec2 v = p / u_size;
    float inside = step(into_left, 0.0);
    float ground = mix(mix(0.62, 0.30, inside), 1.0, u_office);
    c *= mix(ground, 1.0, smoothstep(0.02, 0.60, v.x));
    c *= mix(mix(0.16, 0.7, u_office), 1.0, smoothstep(0.98, 0.60, v.y));
    c *= mix(0.35, 1.0, smoothstep(0.0, 0.16, v.y));
    c += (hash2(gl_FragCoord.xy + fract(u_time) * 61.0) - 0.5) * 0.022;
    color = vec4(max(c, 0.0), 1.0);
}
