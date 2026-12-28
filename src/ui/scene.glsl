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
uniform float u_room;      // which background, see Backdrop in chamber.rs
uniform float u_sample;    // 1 for the small pictures on the publish page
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

vec3 look(vec2 q) {
    return normalize(vec3(q + u_mouse * vec2(0.035, -0.025), 0.95));
}

vec3 hall(vec3 ro, vec3 rd) {
    float w = 1.55, h = 0.92;
    float tx = (w - ro.x * sign(rd.x)) / max(abs(rd.x), 1e-4), ty = (h - ro.y * sign(rd.y)) / max(abs(rd.y), 1e-4);
    bool side = tx < ty;
    float t = min(tx, ty);
    vec3 p = ro + rd * t;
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

vec3 corridor(vec2 q) {
    return hall(vec3(0.0), look(q));
}

float fbm(vec2 p) {
    float sum = 0.0, part = 0.5;
    for (int i = 0; i < 4; i++) {
        sum += part * noise(p);
        p = mat2(1.6, 1.2, -1.2, 1.6) * p + 3.7;
        part *= 0.5;
    }
    return sum;
}

// The same corridor, half under water, on emergency light.
vec3 flooded(vec2 q) {
    vec3 rd = look(q), ro = vec3(0.0, 0.10, 0.0);
    float level = -0.42;
    float t = (level - ro.y) / min(rd.y, -1e-4);
    vec3 at = ro + rd * t;
    vec3 c;
    if (rd.y < 0.0 && abs(at.x) < 1.55) {
        vec2 w = at.xz + vec2(0.0, u_time * 0.22);
        vec2 n = vec2(noise(w * 5.0 + u_time * 0.7), noise(w * 5.0 - u_time * 0.6 + 31.0)) - 0.5;
        n += 0.5 * (vec2(noise(w * 13.0 - u_time), noise(w * 13.0 + u_time + 7.0)) - 0.5);
        n *= 0.16 / (1.0 + t * 0.12);
        vec3 up = normalize(vec3(rd.x + n.x, -rd.y + abs(n.y) * 0.6, rd.z));
        float shine = 0.25 + 0.75 * pow(1.0 - abs(rd.y), 3.0);
        c = hall(at, up) * shine * vec3(0.95, 0.86, 0.86) + vec3(0.006, 0.007, 0.009);
    } else {
        c = hall(ro, rd);
        // Light off the water crawls over the walls.
        vec2 g = q * 7.0;
        float k = abs(noise(g + u_time * 0.5) - noise(g * 1.3 - u_time * 0.4));
        c += vec3(0.05, 0.045, 0.045) * smoothstep(0.10, 0.0, k) * smoothstep(0.7, -0.5, q.y);
    }
    float beat = 0.55 + 0.45 * sin(u_time * 1.6);
    return c * mix(vec3(1.35), vec3(1.7, 0.72, 0.68), 0.45 + 0.3 * beat) + RED * 0.03 * beat;
}

// One wall of machines: rows of units with their lamps.
vec3 rack(vec2 p, float near) {
    float cabinet = floor(p.x / 1.1);
    vec2 f = vec2(fract(p.x / 1.1) * 1.1, p.y);
    float frame = step(0.05, f.x) * step(f.x, 1.05);
    float unit = floor(p.y * 9.0);
    float y = fract(p.y * 9.0);
    float kind = hash2(vec2(cabinet, unit));
    vec3 c = vec3(0.050, 0.052, 0.058) * (0.5 + 0.9 * kind) * smoothstep(0.0, 0.08, y) * smoothstep(1.0, 0.94, y);
    c += vec3(0.020) * step(0.6, kind) * step(0.5, fract(f.x * 26.0)) * step(0.3, y) * step(y, 0.7);
    vec2 slot = vec2(floor(f.x * 22.0), unit);
    vec2 d = (vec2(fract(f.x * 22.0), y) - 0.5) * vec2(1.0 / 22.0, 1.0 / 9.0);
    float id = hash2(slot + cabinet * 17.0);
    float lamp = step(0.62, id) * step(kind, 0.72);
    float busy = step(0.42, hash2(vec2(floor(u_time * (2.0 + 9.0 * fract(id * 37.0)) + id * 90.0), id * 71.0)));
    float r = 0.009 + 0.004 * near;
    vec3 tint = fract(id * 91.0) > 0.86 ? RED * 1.6 : LAMP;
    c += tint * lamp * busy * (smoothstep(r, r * 0.4, length(d)) * 1.3 + 0.10 * exp(-length(d) * 60.0));
    return c * frame;
}

vec3 servers(vec2 q) {
    vec3 rd = look(q);
    float w = 0.92, low = -0.72, high = 1.15;
    float z = u_time * 0.10 + u_seed * 9.0 + u_zoom * 3.0;
    float tx = w / max(abs(rd.x), 1e-4);
    float ty = (rd.y > 0.0 ? high : -low) / max(abs(rd.y), 1e-4);
    float t = min(tx, ty);
    vec3 p = rd * t;
    vec3 c;
    if (tx < ty) {
        c = rack(vec2(p.z + z + (rd.x > 0.0 ? 40.0 : 0.0), p.y - low), clamp(t * 0.25, 0.0, 1.0));
        c += vec3(0.10, 0.102, 0.11) * exp(-(p.y - low) * 2.2);
    } else if (rd.y < 0.0) {
        // The floor is polished, so the lamps stand in it upside down.
        vec3 r2 = vec3(rd.x, -rd.y, rd.z);
        float more = (w - abs(p.x)) / max(abs(rd.x), 1e-4);
        vec3 m = p + r2 * more;
        c = rack(vec2(m.z + z + (rd.x > 0.0 ? 40.0 : 0.0), m.y - low), 1.0) * 0.55 * exp(-(m.y - low) * 0.9);
        float tile = smoothstep(0.015, 0.0, abs(fract((p.z + z) * 1.5) - 0.5) - 0.488);
        c += vec3(0.018) * (1.0 - tile);
        c += LAMP * 0.75 * smoothstep(0.022, 0.010, abs(abs(p.x) - (w - 0.05)));
        c += LAMP * 0.07 * exp(-(w - abs(p.x)) * 7.0);
    } else {
        c = vec3(0.012) + vec3(0.03) * smoothstep(0.05, 0.02, abs(abs(p.x) - 0.35) - 0.12) * step(0.12, fract((p.z + z) * 2.0));
    }
    c = mix(c, vec3(0.045, 0.046, 0.052), 1.0 - exp(-t * 0.10));
    c += RED * u_alarm * 0.22 * pow(0.5 + 0.5 * sin(u_time * 5.0 - t * 0.7), 6.0);
    return c;
}

// A shaft with a burning column in the middle, held by rings.
vec3 reactor(vec2 q) {
    float turn = u_time * 0.05 + u_seed;
    vec2 m = u_mouse * vec2(0.05, -0.04);
    vec3 ro = vec3(0.0, 0.55, -3.1 + u_zoom * 1.2);
    vec3 rd = normalize(vec3(q.x + m.x, q.y - 0.16 + m.y, 1.35));
    float a = dot(rd.xz, rd.xz), b = dot(ro.xz, rd.xz), rr = dot(ro.xz, ro.xz);
    float miss = abs(ro.x * rd.z - ro.z * rd.x) / sqrt(a);
    float pulse = 0.86 + 0.14 * sin(u_time * 2.3) + 0.35 * u_alarm * sin(u_time * 9.0);

    float t = (-b + sqrt(max(b * b - a * (rr - 11.5), 0.0))) / a;
    vec3 p = ro + rd * t;
    float ang = (atan(p.x, p.z) + turn) / 6.2831853 * 22.0;
    float panel = floor(ang), f = fract(ang);
    float tier = floor(p.y * 0.8), g = fract(p.y * 0.8);
    vec3 c = vec3(0.085, 0.087, 0.094) * (0.6 + 0.5 * hash2(vec2(panel, tier)));
    c *= smoothstep(0.0, 0.05, f) * smoothstep(1.0, 0.95, f) * smoothstep(0.0, 0.05, g) * smoothstep(1.0, 0.96, g);
    float slit = smoothstep(0.30, 0.34, f) * smoothstep(0.70, 0.66, f) * smoothstep(0.42, 0.45, g) * smoothstep(0.55, 0.52, g);
    float lit = step(0.55, hash2(vec2(panel * 3.0, tier + 5.0)));
    c *= (0.30 + 0.9 * exp(-abs(p.y - 0.2) * 0.35)) * pulse;
    c += mix(LAMP * 0.6, RED * 1.2, step(0.8, hash(panel + tier * 7.0))) * slit * lit;
    c *= exp(-abs(p.y) * 0.20);

    // The rings, nearest last.
    float core = 0.40;
    float disc = b * b - a * (rr - core * core);
    float near = disc > 0.0 ? (-b - sqrt(disc)) / a : 1e5;
    if (disc > 0.0) {
        vec3 h = ro + rd * near;
        float face = sqrt(disc) / (core * sqrt(a));
        float flow = fbm(vec2(atan(h.x, -h.z) * 2.2 + turn * 4.0, h.y * 2.4 - u_time * 1.7));
        c = mix(RED * 0.9, vec3(1.25, 1.12, 1.02), smoothstep(0.30, 0.95, face * (0.62 + 0.75 * flow))) * pulse;
    }
    for (int i = 0; i < 6; i++) {
        float y = (float(i) - 2.0) * 0.62 + 0.10 * sin(u_time * 0.6 + float(i) * 1.3) - 0.1;
        float at = (y - ro.y) / (abs(rd.y) < 1e-4 ? 1e-4 : rd.y);
        if (at < 0.0 || at > near) continue;
        vec3 h = ro + rd * at;
        float d = length(h.xz);
        float edge = smoothstep(0.64, 0.66, d) * smoothstep(1.06, 1.04, d);
        float spin = atan(h.x, h.z) + turn * (mod(float(i), 2.0) < 0.5 ? 6.0 : -4.0);
        float tooth = smoothstep(0.06, 0.10, abs(fract(spin / 6.2831853 * 12.0) - 0.5));
        vec3 metal = mix(vec3(0.05), vec3(0.62, 0.36, 0.32), exp(-(d - 0.64) * 7.0)) * pulse * (0.45 + 0.55 * tooth);
        metal += LAMP * 0.5 * smoothstep(0.012, 0.0, abs(d - 1.02));
        c = mix(c, metal, edge);
    }
    c += (RED * 0.55 + vec3(0.10)) * exp(-max(miss - core, 0.0) * 2.4) * pulse * 0.55;
    return c;
}

// Trees in fog, lit from behind. Something looks back now and then.
vec3 forest(vec2 q) {
    q += u_mouse * vec2(0.02, -0.01);
    float moon = length(q - vec2(0.38, 0.34));
    vec3 sky = vec3(0.17, 0.175, 0.19) * (0.50 + 1.1 * exp(-moon * 1.4)) + vec3(0.02) * fbm(q * 2.0 + u_time * 0.03);
    vec3 c = sky + LAMP * 0.62 * smoothstep(0.185, 0.175, moon) * (0.78 + 0.3 * fbm(q * 9.0));
    c += LAMP * 0.10 * exp(-moon * 4.0);
    for (int i = 0; i < 6; i++) {
        float n = float(i);
        float near = n / 5.0, wide_open = 1.0;
        float x = q.x * mix(5.2, 1.25, near) + n * 7.3 + u_seed + (u_time * 0.012 + u_mouse.x * 0.05) * (0.5 + n);
        x += 0.05 * sin(q.y * 3.0 + n * 2.0);
        float cell = floor(x), f = fract(x) - 0.5;
        float id = hash(cell + n * 31.0);
        // Some gaps, more of them close by, so the light comes through.
        if (hash(cell * 1.7 + n * 5.0) < 0.12 + 0.38 * near) wide_open = 0.0;
        float lean = (hash(cell + n * 11.0) - 0.5) * 0.16 * q.y;
        float wide = (0.055 + 0.10 * id) * (1.0 - 0.22 * q.y) + 0.02 * noise(vec2(q.y * 14.0, cell));
        float at = f - (id - 0.5) * 0.45 - lean;
        float soft = 0.012 + 0.03 * (1.0 - near);
        float trunk = smoothstep(wide + soft, wide, abs(at));
        // Bare branches.
        float up = q.y * 3.2 + id * 9.0;
        float side = mod(floor(up), 2.0) * 2.0 - 1.0;
        float reach = at * side;
        float twig = smoothstep(0.045, 0.0, abs(fract(up) - 0.25 - reach * 1.1)) * step(0.0, reach) * smoothstep(0.42, 0.10, reach) * step(-0.25, q.y);
        float tree = max(trunk, twig * 0.85) * wide_open;
        float ground = -0.55 - 0.34 * near + 0.06 * noise(vec2(x * 1.5, n));
        tree = max(tree, smoothstep(ground + 0.03, ground, q.y));
        c = mix(c, mix(vec3(0.115, 0.118, 0.128), vec3(0.004), pow(near, 0.7)), tree * 0.96);
        float fog = fbm(vec2(q.x * 1.6 + u_time * (0.03 + 0.012 * n), q.y * 3.0 + n * 5.0));
        c += vec3(0.20, 0.205, 0.22) * fog * smoothstep(0.35, -0.80, q.y) * (1.0 - near * 0.72);
        if (i == 3) {
            float turn = floor(u_time / 7.0), when = fract(u_time / 7.0);
            vec2 e = q - vec2(mix(-0.25, 0.85, hash(turn + u_seed)), -0.16 + 0.10 * hash(turn * 3.0));
            e.x = abs(e.x) - 0.020;
            float open = smoothstep(0.35, 0.40, when) * smoothstep(0.80, 0.77, when) * (1.0 - smoothstep(0.03, 0.0, abs(when - 0.60)));
            c += RED * open * (smoothstep(0.0065, 0.003, length(e * vec2(1.0, 1.6))) * 1.6 + 0.10 * exp(-length(e) * 55.0));
        }
    }
    return c;
}

// Smoke over a fire that has not gone out.
vec3 embers(vec2 q) {
    q += u_mouse * vec2(0.03, -0.02);
    vec2 s = q * 1.1 + vec2(u_seed, 0.0);
    float a = fbm(s * 1.4 + vec2(0.0, -u_time * 0.10));
    float smoke = fbm(s * 2.2 + vec2(a * 1.6 - u_time * 0.03, -u_time * 0.17 + a));
    float low = smoothstep(0.55, -1.05, q.y + 0.35 * a);
    vec3 c = vec3(0.075, 0.074, 0.078) * smoothstep(0.25, 0.85, smoke) * (1.1 - 0.45 * q.y);
    c += RED * low * (0.18 + 0.95 * smoothstep(0.35, 0.75, smoke));
    c += vec3(1.0, 0.55, 0.42) * pow(low, 3.0) * smoothstep(0.52, 0.80, smoke) * 0.75;
    for (int i = 0; i < 4; i++) {
        float n = float(i), size = 3.2 + n * 2.1;
        vec2 g = q * size + vec2(0.35 * sin(u_time * 0.6 + q.y * 2.0 + n * 2.0) + n * 5.0, -u_time * (0.65 + 0.16 * n));
        vec2 id = floor(g);
        float h = hash2(id + n * 13.0);
        if (h < 0.55) continue;
        vec2 f = fract(g) - 0.5 - 0.32 * vec2(sin(h * 60.0 + u_time * 0.8), cos(h * 80.0));
        float life = smoothstep(1.05, -0.7, q.y + (h - 0.7) * 1.2) * (0.6 + 0.4 * sin(u_time * 7.0 * h + h * 50.0));
        float r = length(f * vec2(1.0, 0.75));
        c += (vec3(1.3, 0.62, 0.45) * smoothstep(0.045, 0.015, r) + RED * 0.22 * exp(-r * 13.0)) * life;
    }
    return c;
}

vec3 stars(vec2 q, float size, float many) {
    vec2 g = q * size, id = floor(g);
    float h = hash2(id);
    if (h > many) return vec3(0.0);
    vec2 f = fract(g) - 0.5 - 0.35 * (vec2(hash2(id + 7.0), hash2(id + 19.0)) - 0.5) * 2.0;
    float blink = 0.7 + 0.3 * sin(u_time * (0.6 + 2.0 * fract(h * 311.0)) + h * 400.0);
    float big = 0.4 + 0.6 * fract(h * 977.0);
    return mix(LAMP, vec3(1.0, 0.55, 0.5), step(0.85, fract(h * 173.0))) * blink * big * smoothstep(0.085 * big, 0.0, length(f));
}

// A ringed planet, seen from its night side.
vec3 space(vec2 q) {
    vec2 m = u_mouse;
    vec2 drift = vec2(u_time * 0.0035 + u_seed, 0.0);
    float dust_lane = fbm(vec2(q.x * 0.8 + q.y * 0.9, q.y * 1.4 - q.x * 0.4) * 1.7 + 11.0);
    vec3 c = vec3(0.004, 0.004, 0.006) + mix(vec3(0.05, 0.051, 0.058), RED * 0.16, noise(q * 1.3 + 4.0)) * smoothstep(0.40, 0.85, dust_lane);
    c += stars(q + drift + m * 0.004, 13.0, 0.35) + stars(q + drift * 1.4 + m * 0.008, 7.0, 0.22) * 1.2 + stars(q + drift * 0.7, 27.0, 0.40) * 0.6;

    vec2 o = q - vec2(0.40, -0.06) + m * vec2(-0.02, 0.016);
    float R = 0.56 + u_zoom * 0.1, d = length(o);
    vec3 sun = normalize(vec3(0.72, 0.55, -0.32));
    vec2 tilt = mat2(cos(0.42), sin(0.42), -sin(0.42), cos(0.42)) * o;
    float ring = length(tilt * vec2(1.0, 4.6)) / R;
    float bands = 0.35 + 0.65 * noise(vec2(ring * 34.0, 2.0)) * smoothstep(0.03, 0.05, abs(ring - 1.86));
    float in_ring = smoothstep(1.34, 1.38, ring) * smoothstep(2.28, 2.20, ring) * bands;
    vec3 ring_light = mix(vec3(0.62, 0.60, 0.58), RED * 0.8, smoothstep(1.95, 2.1, ring)) * 0.55;
    // The planet throws its shadow across the far side.
    ring_light *= mix(0.06, 1.0, smoothstep(-0.10, 0.16, dot(o, normalize(sun.xy)) + max(0.0, abs(dot(o, vec2(-sun.y, sun.x)) / length(sun.xy)) - R)));
    if (tilt.y > 0.0) c = mix(c, ring_light, in_ring * 0.85);
    if (d < R + 0.004) {
        vec3 n = vec3(o, -sqrt(max(R * R - d * d, 0.0))) / R;
        float light = smoothstep(-0.12, 0.75, dot(n, sun));
        float turn = u_time * 0.008;
        float land = fbm(vec2(atan(n.x, -n.z) * 1.5 + turn, n.y * 5.0 + 0.6 * fbm(n.xy * 3.0 + turn)));
        vec3 g = mix(vec3(0.10, 0.10, 0.11), vec3(0.50, 0.48, 0.46), smoothstep(0.25, 0.75, land)) * light;
        g += RED * 0.30 * pow(1.0 - abs(n.z), 3.0) * (0.15 + light);
        // Fires on the night side.
        g += RED * 0.7 * smoothstep(0.66, 0.80, fbm(n.xy * 11.0 + 5.0)) * (1.0 - light) * step(0.3, abs(n.z));
        c = mix(c, g, smoothstep(R + 0.003, R - 0.003, d));
    }
    c += (RED * 0.35 + vec3(0.08)) * exp(-max(d - R, 0.0) * 13.0) * step(R, d) * (0.25 + max(dot(o / max(d, 1e-3), sun.xy), 0.0));
    if (tilt.y <= 0.0) c = mix(c, ring_light, in_ring * 0.92);
    return c;
}

// The picture, filling the window. `p` in points.
vec3 art(vec2 p) {
    float zoom = 1.07 + 0.02 * sin(u_time * 0.21) + u_zoom * 0.35;
    float fit = max(u_size.x / u_cover_size.x, u_size.y / u_cover_size.y) * zoom;
    vec2 uv = (p - u_size * 0.5) / (u_cover_size * fit) + 0.5;
    uv += u_mouse * vec2(0.010, 0.008) + vec2(0.006 * sin(u_time * 0.17), 0.0);
    float split = (0.0009 + 0.012 * u_zoom + 0.004 * u_shake) * (uv.x - 0.5) * 2.0;
    return vec3(texture(u_cover, uv + vec2(split, 0)).r, texture(u_cover, uv).g, texture(u_cover, uv - vec2(split, 0)).b);
}

vec2 centered(vec2 p) {
    vec2 q = (p - u_size * 0.5) / u_size.y * 2.0;
    return vec2(q.x, -q.y);
}

vec3 cover(vec2 p) {
    vec3 c = art(p);
    // Thick observation glass: a slow reflection slides across it.
    float glare = sin((p.x + p.y * 0.55) / u_size.y * 3.1 - u_time * 0.12);
    return c + vec3(0.055) * smoothstep(0.88, 1.0, glare) + vec3(0.03) * smoothstep(0.7, 0.72, glare) * smoothstep(0.80, 0.78, glare);
}

// Water on a window. xy bends the view, z says how clear the glass is there.
vec3 drops(vec2 q) {
    vec3 sum = vec3(0.0);
    for (int i = 0; i < 2; i++) {
        float n = float(i);
        vec2 cells = vec2(5.5 + n * 4.0, 1.15 + n * 0.7);
        vec2 g = q * cells + n * 17.0;
        float column = floor(g.x), h = hash(column + n * 41.0);
        g.y += u_time * (0.16 + 0.22 * h) + h * 20.0;
        float row = floor(g.y), k = hash2(vec2(column, row + n * 9.0));
        if (k < 0.35) continue;
        vec2 f = fract(g) - vec2(0.5, 0.0);
        // It sticks, then runs.
        float run = u_time * (0.25 + 0.3 * k) + k * 30.0;
        float y = 0.30 + 0.16 * (sin(run) + 0.4 * sin(run * 2.7));
        float x = (k - 0.67) * 0.9 + 0.05 * sin(g.y * 9.0 + k * 40.0);
        vec2 d = (f - vec2(x, y)) / cells;
        float r = (0.016 + 0.016 * k) * (n < 0.5 ? 1.0 : 0.7);
        float bead = smoothstep(r, r * 0.55, length(d * vec2(1.0, 0.8)));
        float trail = smoothstep(r * 0.75, r * 0.25, abs(d.x)) * smoothstep(0.0, 0.02, d.y) * smoothstep(0.42, 0.0, d.y);
        sum.xy += d / r * bead;
        sum.xy += vec2(d.x / r, 0.0) * trail * 0.35;
        sum.z = max(sum.z, max(bead, trail * 0.8));
    }
    vec2 g = q * 21.0, id = floor(g);
    float h = hash2(id);
    float life = fract(u_time * 0.045 + h * 13.0);
    vec2 d = fract(g) - 0.5 - 0.5 * (vec2(hash2(id + 3.0), hash2(id + 8.0)) - 0.5);
    float r = (0.10 + 0.17 * h) * smoothstep(0.0, 0.1, life) * smoothstep(1.0, 0.6, life);
    float bead = smoothstep(r, r * 0.5, length(d)) * step(0.35, h);
    sum.xy += d / max(r, 0.01) * bead * 0.8;
    sum.z = max(sum.z, bead);
    return sum;
}

vec3 rain(vec2 p, vec2 q) {
    vec3 w = drops(centered(p));
    vec3 c;
    if (u_cover_size.x < 1.0) {
        c = forest(q - w.xy * 0.22) * (0.8 + 0.5 * w.z);
    } else {
        vec2 to = p + w.xy * vec2(-1.0, 1.0) * u_size.y * 0.10;
        // The glass is misted wherever no water ran down it.
        float mist = (1.0 - w.z) * u_size.y * 0.011;
        c = art(to);
        for (int i = 0; i < 8; i++) {
            float a = float(i) * 2.399 + hash2(p) * 0.6;
            c += art(to + mist * sqrt(float(i) + 0.7) * 0.75 * vec2(cos(a), sin(a)));
        }
        c = c / 9.0;
        c = mix(c * 0.74 + vec3(0.030, 0.031, 0.034), c * 1.02, w.z);
    }
    c += vec3(0.16) * smoothstep(0.55, 1.0, w.z) * smoothstep(0.35, 0.95, -w.x * 0.5 + w.y * 0.8);
    // Far lightning.
    float strike = floor(u_time / 11.0), at = fract(u_time / 11.0) * 11.0;
    float flash = step(0.45, hash(strike)) * (exp(-at * 7.0) + 0.7 * exp(-abs(at - 0.24) * 16.0));
    return c * (1.0 + 0.65 * flash) + vec3(0.020) * flash;
}

// The same place on a guard's monitor.
vec3 camera(vec2 p, vec2 q) {
    vec2 v = p / u_size - 0.5;
    v *= 0.93 + 0.17 * dot(v, v);
    float line = floor(p.y / 2.0), beat = floor(u_time * 12.0);
    float bad = step(0.90, hash(floor(u_time / 1.7) + 3.0)) * step(0.55, hash(beat));
    v.x += bad * 0.018 * (noise(vec2(line * 0.07, beat)) - 0.5) * 3.0;
    float roll = fract(v.y + 0.5 - u_time * 0.07);
    v.x += 0.0035 * smoothstep(0.93, 1.0, roll);
    float pan = 0.022 * sin(u_time * 0.19);
    vec2 to = (v + vec2(pan, 0.0)) * 0.94 * u_size + u_size * 0.5;
    vec3 c = u_cover_size.x < 1.0 ? corridor(q - vec2(pan * 3.0, 0.0)) * 1.3 : art(to);
    float g = dot(c, vec3(0.30, 0.58, 0.12));
    g = pow(g, 0.86) * 0.92 + 0.022;
    g += (hash2(floor(p) + fract(u_time) * 91.0) - 0.5) * 0.085;
    g *= 0.86 + 0.14 * sin(p.y * 3.14159 * 0.66);
    g += 0.05 * smoothstep(0.90, 1.0, roll) + 0.10 * bad * step(0.7, hash(line + beat));
    g *= 1.0 - 1.15 * dot(v, v);
    c = g * vec3(0.95, 1.0, 0.985);

    // Frame marks, and the lamp that says it is recording.
    float unit = u_size.y / 100.0;
    vec2 e = u_size * 0.5 - abs(p - u_size * 0.5) - vec2(5.0, 13.0) * unit;
    float arm = 6.0 * unit, thick = max(0.30 * unit, 0.7);
    float corner = step(0.0, min(e.x, e.y)) * step(max(min(e.x, e.y), 0.0), thick) * step(max(e.x, e.y), arm);
    c = mix(c, vec3(0.80), corner * 0.75);
    vec2 l = p - vec2(u_size.x - 9.5 * unit, 17.5 * unit);
    c = mix(c, RED * 1.15, smoothstep(1.5 * unit, 1.2 * unit, length(l)) * step(0.45, fract(u_time * 0.7)));
    return c;
}

vec3 chamber(vec2 p) {
    int room = int(u_room + 0.5);
    float away = mix(0.42, 0.62 - u_size.x / u_size.y, u_office) * (1.0 - u_sample);
    vec2 q = centered(p) - vec2(away, 0.0);
    bool drawn = u_cover_size.x > 1.0;
    if (room == 0 && drawn) return cover(p);
    if (room == 1) return rain(p, q);
    if (room == 2) return camera(p, q);
    if (room == 4) return flooded(q);
    if (room == 5) return servers(q);
    if (room == 6) return reactor(q);
    if (room == 7) return forest(q);
    if (room == 8) return embers(q);
    if (room == 9) return space(q);
    return corridor(q);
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
    if (u_sample > 0.5) {
        color = vec4(max(chamber(p), 0.0), 1.0);
        return;
    }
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
