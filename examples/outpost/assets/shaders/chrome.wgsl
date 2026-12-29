// The shapes of Outpost's interface, a shape program of ebegine's Draw2d. `params` is
// (size, kind, amount, more), where `size` is the cut of the corners or the arm of a
// bracket, and `amount` and `more` mean what each kind says.

const PANEL: i32 = 0;    // cut corners, a lit rim and scan lines
const BUTTON: i32 = 1;   // a panel that lights up: amount is how much, 0 to 1
const BAR: i32 = 2;      // slanted segments: amount of them filled, more of them in all
const BRACKETS: i32 = 3; // the four corners alone, `stroke` thick
const GLOW: i32 = 4;     // a soft ellipse: more is how fast it falls off
const STRIPES: i32 = 5;  // hazard stripes, more apart, moving at amount
const RADAR: i32 = 6;    // a grid, more apart, with a sweep going round

// a box with its top left and bottom right corners cut off
fn cut_box(p: vec2f, half: vec2f, cut: f32) -> f32 {
    let top = cut - (p.x + half.x) - (p.y + half.y);
    let bottom = cut - (half.x - p.x) - (half.y - p.y);
    return max(sd_box(p, half), max(top, bottom) * 0.70710678);
}

fn shape_sdf(s: Shape2d) -> f32 {
    let kind = i32(s.params.y + 0.5);
    if kind <= BUTTON || kind == RADAR || kind == STRIPES {
        return cut_box(s.p, s.half, s.params.x);
    }
    return sd_box(s.p, s.half);
}

// a panel's colour: its fill, darker every third line, lit along the rim by `aux`
fn plate(s: Shape2d, d: f32) -> vec4f {
    var color = s.color;
    let line = 0.5 + 0.5 * sin(s.p.y * 2.0943951);
    color = vec4f(color.rgb * (1.0 - 0.10 * line), color.a);
    let rim = exp(min(d, 0.0) / 7.0);
    color = vec4f(color.rgb + s.aux.rgb * rim * 0.16 * s.aux.a, color.a);
    let pixel = max(fwidth(d), 0.0001);
    let edge = clamp(1.0 - abs(d + max(s.stroke, pixel) * 0.5) / max(s.stroke * 0.5 + pixel * 0.5, pixel), 0.0, 1.0);
    let lit = edge * s.aux.a * step(0.001, s.stroke);
    return vec4f(mix(color.rgb, s.aux.rgb, lit), max(color.a, lit));
}

fn shape_fill(s: Shape2d, d: f32) -> vec4f {
    let kind = i32(s.params.y + 0.5);
    if kind == BUTTON {
        var color = plate(s, d);
        let on = s.params.z;
        // a light that crosses the button now and then
        let across = fract(s.time * 0.55) * (s.half.x * 2.0 + 260.0) - s.half.x - 100.0;
        let sweep = smoothstep(46.0, 0.0, abs(s.p.x + s.p.y * 0.7 - across));
        color = vec4f(color.rgb + s.aux.rgb * sweep * 0.16 * on, color.a);
        // and a bar of the accent down its left side
        let strip = step(s.p.x, -s.half.x + 5.0) * on;
        return vec4f(mix(color.rgb, s.aux.rgb, strip), max(color.a, strip));
    }
    if kind == BAR {
        let count = max(s.params.w, 1.0);
        let lean = s.p.x + s.p.y * 0.5;
        let u = (lean + s.half.x) / (s.half.x * 2.0);
        let place = fract(u * count) * s.half.x * 2.0 / count;
        let pixel = max(fwidth(lean), 0.0001);
        let gap = 1.0 - clamp((place - 2.0) / pixel + 0.5, 0.0, 1.0);
        let filled = step(floor(u * count) + 0.5, s.params.z * count);
        var color = mix(s.aux, s.color, filled);
        color = vec4f(color.rgb * (1.0 - 0.18 * step(0.0, s.p.y) * filled), color.a);
        let inside = step(0.0, u) * step(u, 1.0);
        return vec4f(color.rgb, color.a * (1.0 - gap * step(1.5, count)) * inside);
    }
    if kind == BRACKETS {
        let q = abs(s.p);
        let thick = max(s.stroke, 1.0);
        let arm = s.params.x;
        let upright = step(s.half.x - thick, q.x) * step(s.half.y - arm, q.y);
        let level = step(s.half.y - thick, q.y) * step(s.half.x - arm, q.x);
        return vec4f(s.color.rgb, s.color.a * max(upright, level));
    }
    if kind == GLOW {
        let far = length(s.p / s.half);
        return vec4f(s.color.rgb, s.color.a * pow(clamp(1.0 - far, 0.0, 1.0), max(s.params.w, 0.1)));
    }
    if kind == STRIPES {
        let along = fract((s.p.x + s.p.y) / s.params.w - s.time * s.params.z);
        return vec4f(s.color.rgb, s.color.a * step(0.5, along));
    }
    if kind == RADAR {
        let apart = max(s.params.w, 4.0);
        let corner = s.p + s.half;
        let grid = max(step(fract(corner.x / apart) * apart, 1.0), step(fract(corner.y / apart) * apart, 1.0));
        let turn = fract(atan2(s.p.y, s.p.x) / 6.2831853 - s.time * 0.22);
        let sweep = pow(turn, 9.0) * 0.16;
        let base = mix(s.color.rgb, s.aux.rgb, grid * s.aux.a * 0.35 + sweep);
        return vec4f(base, s.color.a);
    }
    return plate(s, d);
}
