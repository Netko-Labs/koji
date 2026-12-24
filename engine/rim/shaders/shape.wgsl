// Every shape there is: a box, a glyph or a shadow, as one instance of a quad. The distances, the blur and the
// weight of letters are those of mirin's renderer (forks/sumi, shaders.wgsl), so that the pictures are the same.

const GLYPH: u32 = 1u;
const SHADOW: u32 = 2u;
const ATLAS: u32 = 2048u;
const PI: f32 = 3.1415926;

struct Layer {
    // 2 over the size of the window.
    scale: vec2<f32>,
    offset: vec2<f32>,
    // Left, top, right, bottom.
    cut: vec4<f32>,
    radius: f32,
    opacity: f32,
}

var<push_constant> layer: Layer;
@group(0) @binding(0) var<storage, read> atlas: array<u32>;

struct Shape {
    @builtin(vertex_index) corner: u32,
    @location(0) rect: vec4<f32>,
    @location(1) fill: vec4<f32>,
    @location(2) edge: u32,
    @location(3) round: vec2<f32>,
    @location(4) at: vec2<u32>,
    @location(5) kind: u32,
}

struct Seen {
    @builtin(position) position: vec4<f32>,
    // The middle, and from there to the right and the bottom.
    @location(0) @interpolate(flat) rect: vec4<f32>,
    @location(1) @interpolate(flat) fill: vec4<f32>,
    // The border's colour. Of a shadow: half its size, 1 over the blur, its shorter side.
    @location(2) @interpolate(flat) edge: vec4<f32>,
    // Radius and border. Of a shadow: radius, and what `blurred` needs.
    @location(3) @interpolate(flat) round: vec4<f32>,
    // Of a glyph what turns a place in the window into one in the atlas, of a shadow what casts it.
    @location(4) @interpolate(flat) place: vec4<f32>,
    @location(5) @interpolate(flat) kind: u32,
}

fn erf(x_: f32) -> f32 {
    let x = clamp(x_, -10.0, 10.0) * (2.0 / sqrt(PI));
    let xx = x * x;
    let y = x + (0.24295 + (0.03395 + 0.0104 * xx) * xx) * (x * xx);
    return y / sqrt(1.0 + y * y);
}

fn to_signed(n: u32) -> f32 {
    return f32(i32(n << 16u) >> 16u);
}

@vertex
fn vertex(shape: Shape) -> Seen {
    let unit = vec2<f32>(f32(shape.corner & 1u), f32(shape.corner >> 1u));
    var origin = shape.rect.xy + layer.offset;
    let size = shape.rect.zw;
    var out: Seen;
    var grown = 0.0;
    out.fill = vec4<f32>(shape.fill.rgb, shape.fill.a * layer.opacity);
    out.kind = shape.kind;
    let radius = min(shape.round.x, 0.5 * min(size.x, size.y));
    if (shape.kind == GLYPH) {
        origin = floor(origin + 0.5);
        out.place = vec4<f32>(vec2<f32>(shape.at) - origin, 0.0, 0.0);
    } else if (shape.kind == SHADOW) {
        // Raph Levien's: https://raphlinus.github.io/graphics/2020/04/21/blurred-rounded-rects.html
        let s = max(shape.round.y * sqrt(2.0), 1e-6);
        let least = min(size.x, size.y);
        let r0 = min(sqrt(radius * radius + 1.15 * 1.15 * s * s), 0.5 * least);
        let r1 = min(sqrt(radius * radius + 4.0 * s * s), 0.5 * least);
        let extent = 0.5 * size / s;
        let delta = 1.25 * s * (exp(-extent.x * extent.x) - exp(-extent.y * extent.y));
        let even = vec2<f32>(size.x + min(delta, 0.0), size.y - max(delta, 0.0));
        let peak = 0.5 * (max(even.x, even.y) - 0.5 * radius) / s;
        out.edge = vec4<f32>(0.5 * even, 1.0 / s, least);
        out.round = vec4<f32>(radius, r1, 2.0 * r1 / r0, 0.5 * erf(peak));
        let caster = 0.5 * vec2<f32>(f32(shape.edge & 0xffffu), f32(shape.edge >> 16u));
        out.place = vec4<f32>(origin + vec2<f32>(to_signed(shape.at.x), to_signed(shape.at.y)) + caster, caster);
        grown = ceil(3.0 * shape.round.y);
    } else {
        let edge = unpack4x8unorm(shape.edge);
        out.edge = vec4<f32>(edge.rgb, edge.a * layer.opacity);
        out.round = vec4<f32>(radius, shape.round.y, 0.0, 0.0);
    }
    out.rect = vec4<f32>(origin + 0.5 * size, 0.5 * size);
    let at = origin - grown + unit * (size + 2.0 * grown);
    out.position = vec4<f32>(at * layer.scale - 1.0, 0.0, 1.0);
    return out;
}

// How far outside of a round box: `corner` is from the middle of its nearest corner, away from the box.
fn outside(corner: vec2<f32>, radius: f32) -> f32 {
    return length(max(corner, vec2<f32>(0.0))) + min(max(corner.x, corner.y), 0.0) - radius;
}

// How much of a glyph a place has, as light letters on dark want it: Windows Terminal's correction (MIT), at
// a contrast of 1 and a gamma of 1.8.
fn coverage(seen: Seen) -> f32 {
    let at = vec2<u32>(seen.position.xy + seen.place.xy);
    let word = atlas[(at.y * ATLAS + at.x) >> 2u];
    let raw = f32((word >> ((at.x & 3u) * 8u)) & 255u) / 255.0;
    let light = dot(seen.fill.rgb, vec3<f32>(0.30, 0.59, 0.11));
    let more = saturate(4.0 * (0.75 - light));
    let a = raw * (more + 1.0) / (raw * more + 1.0);
    let bend = (0.148058 * light - 0.894597) * a + (1.475939 * light - 0.324669);
    return a + a * (1.0 - a) * bend;
}

fn blurred(seen: Seen, from_middle: vec2<f32>) -> f32 {
    let r1 = seen.round.y;
    let power = seen.round.z;
    let p0 = abs(from_middle) - (seen.edge.xy - r1);
    let p1 = max(p0, vec2<f32>(0.0));
    var d = p1.x + p1.y;
    if (p1.x > 0.0 && p1.y > 0.0) {
        d = pow(pow(p1.x, power) + pow(p1.y, power), 1.0 / power);
    }
    d += min(max(p0.x, p0.y), 0.0) - r1;
    return seen.round.w * (erf(seen.edge.z * (seen.edge.w + d)) - erf(seen.edge.z * d));
}

// The fill, and the border as a layer of its own over it. Premultiplied, like all that `fragment` works with.
fn box(seen: Seen, from_middle: vec2<f32>) -> vec4<f32> {
    let fill = over_nothing(seen.fill);
    let radius = seen.round.x;
    let border = select(seen.round.y, -0.5, seen.round.y == 0.0);
    let past = abs(from_middle) - seen.rect.zw;
    let corner = past + radius;
    let straight = past + border;
    if (max(straight.x, straight.y) < -0.5 && min(corner.x, corner.y) < 0.0) {
        return fill;
    }
    let outer = outside(corner, radius);
    let there = saturate(0.5 - outer);
    var inner = -max(straight.x, straight.y);
    if (min(corner.x, corner.y) > 0.0) {
        inner = select(-(outer + border), -1.0, max(straight.x, straight.y) > 0.0);
    }
    let edge = over_nothing(seen.edge) * there * saturate(0.5 - inner);
    return edge + fill * there * (1.0 - edge.a);
}

fn over_nothing(colour: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(colour.rgb * colour.a, colour.a);
}

@fragment
fn fragment(seen: Seen) -> @location(0) vec4<f32> {
    let from_middle = seen.position.xy - seen.rect.xy;
    var colour: vec4<f32>;
    if (seen.kind == GLYPH) {
        colour = over_nothing(seen.fill) * coverage(seen);
    } else if (seen.kind == SHADOW) {
        colour = over_nothing(seen.fill);
        if (seen.edge.z > 1e5) {
            colour *= saturate(0.5 - outside(abs(from_middle) - seen.rect.zw + seen.round.x, seen.round.x));
        } else {
            colour *= blurred(seen, from_middle);
        }
        if (seen.place.z > 0.0) {
            let caster = abs(seen.position.xy - seen.place.xy) - seen.place.zw;
            colour *= saturate(0.5 + outside(caster + seen.round.x, seen.round.x));
        }
    } else {
        colour = box(seen, from_middle);
    }
    if (layer.radius > 0.0) {
        let half = 0.5 * (layer.cut.zw - layer.cut.xy);
        let corner = abs(seen.position.xy - layer.cut.xy - half) - half + layer.radius;
        colour *= saturate(0.5 - outside(corner, layer.radius));
    }
    return colour;
}
