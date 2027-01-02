// Balls and sticks are worked out for each pixel on a flat piece that covers them.

struct Seen {
    turn: mat4x4<f32>,
    centre: vec4<f32>,
    // The colour distant atoms fade into, and whether they do.
    background: vec4<f32>,
    // One over the half height; width over height; depth of the scene's middle, and its reach.
    frame: vec4<f32>,
};
@group(0) @binding(0) var<uniform> seen: Seen;

const OUTLINE = vec3(1.0, 0.58, 0.05);
const OUTLINE_WIDTH = 0.11;
// The flat piece is a little larger, so that no edge is cut.
const SPARE = 1.02;

fn turned(p: vec3<f32>) -> vec3<f32> {
    return (seen.turn * vec4(p - seen.centre.xyz, 0.0)).xyz;
}

// From -1 at the back of the scene to 1 at its front.
fn nearness(z: f32) -> f32 {
    return (z - seen.frame.z) / seen.frame.w;
}

fn depth(z: f32) -> f32 {
    return 0.5 - 0.5 * nearness(z);
}

fn on_screen(v: vec3<f32>) -> vec4<f32> {
    return vec4(v.x * seen.frame.x / seen.frame.y, v.y * seen.frame.x, depth(v.z), 1.0);
}

fn lit(normal: vec3<f32>, colour: vec3<f32>, z: f32) -> vec4<f32> {
    let light = normalize(vec3(-0.35, 0.55, 0.85));
    let halfway = normalize(light + vec3(0.0, 0.0, 1.0));
    let shine = pow(max(dot(normal, halfway), 0.0), 60.0);
    let bright = colour * (0.38 + 0.66 * max(dot(normal, light), 0.0)) + vec3(0.28 * shine);
    let fade = seen.background.a * clamp(0.18 - 0.5 * nearness(z), 0.0, 0.62);
    return vec4(mix(bright, seen.background.rgb, fade), 1.0);
}

fn corner(i: u32) -> vec2<f32> {
    return vec2(f32(i & 1u) * 2.0 - 1.0, f32(i >> 1u) * 2.0 - 1.0);
}

struct Pixel {
    @location(0) colour: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

struct Ball {
    @builtin(position) position: vec4<f32>,
    @location(0) from_centre: vec2<f32>,
    @location(1) @interpolate(flat) colour: vec3<f32>,
    // Depth of the centre, radius, and radius with the outline.
    @location(2) @interpolate(flat) sizes: vec3<f32>,
};

@vertex fn ball_corner(
    @builtin(vertex_index) i: u32,
    @location(0) ball: vec4<f32>,
    @location(1) colour: vec4<f32>,
) -> Ball {
    let outer = ball.w + colour.a * OUTLINE_WIDTH;
    let centre = turned(ball.xyz);
    var out: Ball;
    out.from_centre = corner(i) * outer * SPARE;
    out.position = on_screen(centre + vec3(out.from_centre, 0.0));
    out.colour = colour.rgb;
    out.sizes = vec3(centre.z, ball.w, outer);
    return out;
}

@fragment fn ball_pixel(in: Ball) -> Pixel {
    let off = dot(in.from_centre, in.from_centre);
    let radius = in.sizes.y;
    if off > in.sizes.z * in.sizes.z { discard; }
    if off > radius * radius { return Pixel(vec4(OUTLINE, 1.0), depth(in.sizes.x)); }
    let height = sqrt(radius * radius - off);
    let z = in.sizes.x + height;
    return Pixel(lit(vec3(in.from_centre, height) / radius, in.colour, z), depth(z));
}

struct Stick {
    @builtin(position) position: vec4<f32>,
    @location(0) at: vec2<f32>,
    @location(1) @interpolate(flat) start: vec3<f32>,
    @location(2) @interpolate(flat) along: vec3<f32>,
    @location(3) @interpolate(flat) radius: f32,
    @location(4) @interpolate(flat) first: vec3<f32>,
    @location(5) @interpolate(flat) second: vec3<f32>,
};

@vertex fn stick_corner(
    @builtin(vertex_index) i: u32,
    @location(0) start: vec4<f32>,
    @location(1) end: vec4<f32>,
    @location(2) first: vec4<f32>,
    @location(3) second: vec4<f32>,
) -> Stick {
    let a = turned(start.xyz);
    let b = turned(end.xyz);
    let radius = start.w;
    let across = b.xy - a.xy;
    let length = length(across);
    // Seen from its end, a stick has no direction on the screen.
    var along = vec2(1.0, 0.0);
    if length > 1e-5 { along = across / length; }
    let c = corner(i);
    let side = vec2(-along.y, along.x) * c.x + along * c.y;
    var out: Stick;
    out.at = select(a.xy, b.xy, c.y > 0.0) + side * radius * SPARE;
    out.position = on_screen(vec3(out.at, max(a.z, b.z)));
    out.start = a;
    out.along = b - a;
    out.radius = radius;
    out.first = first.rgb;
    out.second = second.rgb;
    return out;
}

// Where the line of sight enters an open cylinder.
@fragment fn stick_pixel(in: Stick) -> Pixel {
    let length = length(in.along);
    let axis = in.along / length;
    let start = vec3(in.at, 0.0) - vec3(in.start.xy, 0.0);
    let sight = vec3(0.0, 0.0, 1.0);
    let sight_across = sight - axis * axis.z;
    let start_across = start - axis * dot(start, axis);
    let a = dot(sight_across, sight_across);
    let b = dot(sight_across, start_across);
    let c = dot(start_across, start_across) - in.radius * in.radius;
    let root = b * b - a * c;
    if a < 1e-6 || root < 0.0 { discard; }
    let hit = start + sight * ((sqrt(root) - b) / a);
    let part = dot(hit, axis);
    if part < 0.0 || part > length { discard; }
    let z = in.start.z + hit.z;
    let colour = select(in.first, in.second, part > 0.5 * length);
    return Pixel(lit((hit - axis * part) / in.radius, colour, z), depth(z));
}

// Halves a picture that was drawn at twice its size.

@group(0) @binding(0) var large: texture_2d<f32>;

@vertex fn whole_screen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4(corner(i), 0.0, 1.0);
}

@fragment fn mean_of_four(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(at.xy) * 2;
    return 0.25 * (textureLoad(large, p, 0) + textureLoad(large, p + vec2(1, 0), 0)
        + textureLoad(large, p + vec2(0, 1), 0) + textureLoad(large, p + vec2(1, 1), 0));
}
