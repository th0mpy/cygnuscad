struct View {
    clip: mat4x4f,
    // Turns normals towards the viewer.
    turn: mat4x4f,
    // x: draw edges, y: width of the image, z: nodes that fit, w: studio light
    settings: vec4u,
}

@group(0) @binding(0) var<uniform> view: View;

// Depths are kept in steps of 24 bits, as in the usual OpenGL depth buffer.
// Surfaces that lie in each other then mostly get equal depths.
const DEPTH_STEPS = 16777215.0;

fn steps(z: f32) -> u32 {
    return u32(floor(clamp(z, 0.0, 1.0) * DEPTH_STEPS + 0.5));
}

fn depth(steps: u32) -> f32 {
    return f32(steps) / 16777216.0;
}

struct Pixel {
    @location(0) color: vec4f,
    @builtin(frag_depth) depth: f32,
}

// Surfaces

struct Corner {
    @builtin(position) @invariant position: vec4f,
    @location(0) color: vec4f,
    @location(1) plain: vec4f,
    @location(2) sides: vec3f,
    // Towards the viewer, with whether light has an effect.
    @location(3) @interpolate(flat) normal: vec4f,
}

@vertex
fn surface_corner(
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) color: vec4f,
    @location(3) sides: vec4f,
) -> Corner {
    let light = normalize(vec3f(-1.0, 1.0, 1.0));
    let shade = 0.2 + abs(dot((view.turn * vec4f(normal, 0.0)).xyz, light));
    var out: Corner;
    out.position = view.clip * vec4f(position, 1.0);
    out.color = vec4f(color.rgb * mix(1.0, shade, sides.w), color.a);
    out.plain = color;
    out.sides = sides.xyz;
    out.normal = vec4f((view.turn * vec4f(normal, 0.0)).xyz, sides.w);
    return out;
}

// A large soft light above, a weaker one from the side, and a little shine.
fn studio(color: vec3f, normal: vec3f) -> vec3f {
    let sky = 0.5 + 0.5 * normal.y;
    let main = max(dot(normal, normalize(vec3f(-0.45, 0.7, 0.55))), 0.0);
    let side = max(dot(normal, normalize(vec3f(0.8, 0.1, 0.6))), 0.0);
    let shine = pow(max(dot(normal, normalize(vec3f(-0.25, 0.45, 0.86))), 0.0), 40.0);
    return color * (0.55 + 0.14 * sky + 0.3 * main + 0.3 * side) + 0.07 * shine;
}

@fragment
fn surface(in: Corner, @builtin(front_facing) front: bool) -> Pixel {
    var color = in.color;
    if view.settings.w != 0 && in.normal.w > 0.0 {
        // What was cut out is seen from behind.
        let normal = normalize(select(-in.normal.xyz, in.normal.xyz, front));
        color = vec4f(studio(in.plain.rgb, normal), color.a);
    }
    let d = fwidth(in.sides);
    if view.settings.x != 0 {
        let inside = smoothstep(vec3f(0.0), 1.414 * d, in.sides);
        let edge = vec4f((in.plain.rgb + 1.0) / 2.0, 1.0);
        color = mix(edge, color, min(min(inside.x, inside.y), inside.z));
    }
    return Pixel(color, depth(steps(in.position.z)));
}

// Lines and the background, already in place

struct Flat {
    @builtin(position) position: vec4f,
    @location(0) color: vec4f,
}

@vertex
fn flat_corner(@location(0) position: vec3f, @location(1) color: vec4f) -> Flat {
    return Flat(vec4f(position, 1.0), color);
}

@fragment
fn flat_pixel(in: Flat) -> Pixel {
    return Pixel(in.color, depth(steps(in.position.z)));
}

// Products. First every surface of a product is recorded, giving a list for
// each pixel. Then the nearest place that is inside all shapes to intersect and
// outside all shapes to subtract is found. Surfaces at that depth are visible.

struct Node {
    // One more than the index of the next node, or zero at the end.
    next: u32,
    shape: u32,
    // Twice the depth, plus one for the back of a surface. Where both are at the
    // same depth, the front comes first.
    place: u32,
}

struct Counter {
    now: atomic<u32>,
    most: atomic<u32>,
}

@group(1) @binding(0) var<storage, read_write> first: array<atomic<u32>>;
@group(1) @binding(1) var<storage, read_write> nodes: array<Node>;
@group(1) @binding(2) var<storage, read_write> counter: Counter;

struct Shape {
    @builtin(position) @invariant position: vec4f,
    @location(0) @interpolate(flat) shape: u32,
}

@vertex
fn shape_corner(@location(0) position: vec3f, @builtin(instance_index) shape: u32) -> Shape {
    return Shape(view.clip * vec4f(position, 1.0), shape);
}

fn pixel(position: vec4f) -> u32 {
    return u32(position.y) * view.settings.y + u32(position.x);
}

@fragment
fn record(in: Shape, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let i = atomicAdd(&counter.now, 1u);
    if i < view.settings.z {
        let place = steps(in.position.z) * 2 + select(1u, 0u, front);
        nodes[i] = Node(atomicExchange(&first[pixel(in.position)], i + 1), in.shape, place);
    }
    atomicMax(&counter.most, i + 1);
    return vec4f(0.0);
}

fn before(a: u32, b: u32) -> bool {
    let x = nodes[a - 1];
    let y = nodes[b - 1];
    return x.shape < y.shape || (x.shape == y.shape && x.place <= y.place);
}

// Merge sort by shape and depth, joining ever longer runs.
fn sorted(start: u32) -> u32 {
    var list = start;
    var length = 1u;
    var merges = 2u;
    while merges > 1 {
        var a = list;
        var tail = 0u;
        merges = 0;
        list = 0;
        while a != 0 {
            merges += 1;
            var b = a;
            var left = 0u;
            while left < length && b != 0 {
                left += 1;
                b = nodes[b - 1].next;
            }
            var right = length;
            while left > 0 || (right > 0 && b != 0) {
                var least: u32;
                if left > 0 && (right == 0 || b == 0 || before(a, b)) {
                    least = a;
                    a = nodes[a - 1].next;
                    left -= 1;
                } else {
                    least = b;
                    b = nodes[b - 1].next;
                    right -= 1;
                }
                if tail == 0 {
                    list = least;
                } else {
                    nodes[tail - 1].next = least;
                }
                tail = least;
            }
            a = b;
        }
        if tail != 0 {
            nodes[tail - 1].next = 0;
        }
        length *= 2;
    }
    return list;
}

@vertex
fn everywhere(@builtin(vertex_index) i: u32, @builtin(instance_index) positive: u32) -> Shape {
    return Shape(vec4f(f32(i & 1) * 4.0 - 1.0, f32(i >> 1) * 4.0 - 1.0, 0.0, 1.0), positive);
}

const NOWHERE = 0xffffffffu;
// What is taken away to look inside. The viewer may be in it.
const CUT = 0xfffffff0u;

// Shapes with a lower number than `positive` are intersected, others subtracted.
fn visible_depth(list: u32, positive: u32) -> u32 {
    var at = 0u;
    var start = NOWHERE;
    while at != start {
        start = at;
        var found = 0u;
        var i = list;
        while i != 0 {
            let shape = nodes[i - 1].shape;
            var inside = false;
            // Within a shape, more fronts than backs have been passed.
            var fronts = 0;
            var enter = 0u;
            let within = shape == CUT && (nodes[i - 1].place & 1) == 1;
            if within {
                fronts = 1;
            }
            while i != 0 && nodes[i - 1].shape == shape {
                let place = nodes[i - 1].place;
                i = nodes[i - 1].next;
                if (place & 1) == 0 {
                    fronts += 1;
                    if fronts == 1 {
                        enter = place >> 1;
                    }
                } else {
                    fronts -= 1;
                }
                let last = i == 0 || nodes[i - 1].shape != shape;
                // A shape to intersect may be open at the back.
                let left = (place & 1) == 1 && fronts == 0;
                if !left && !(last && fronts > 0) {
                    continue;
                }
                let leave = select(NOWHERE, place >> 1, left);
                if shape < positive {
                    if !inside && leave >= at {
                        inside = true;
                        at = max(at, enter);
                    }
                } else if left && (enter < at || within) && at < leave {
                    at = leave;
                }
            }
            if inside {
                found += 1;
            }
        }
        if found < positive {
            return NOWHERE;
        }
    }
    return at;
}

@fragment
fn resolve(in: Shape) -> Pixel {
    let list = atomicExchange(&first[pixel(in.position)], 0u);
    if list == 0 {
        discard;
    }
    let found = visible_depth(sorted(list), in.shape);
    if found == NOWHERE {
        discard;
    }
    return Pixel(vec4f(0.0), depth(found));
}

// Makes a picture that was drawn larger small again

@group(0) @binding(0) var large: texture_2d<f32>;

@fragment
fn shrink(in: Shape) -> @location(0) vec4f {
    let corner = vec2u(in.position.xy) * 2;
    var sum = vec4f(0.0);
    for (var i = 0u; i < 4; i++) {
        sum += textureLoad(large, corner + vec2u(i & 1, i >> 1), 0);
    }
    return sum / 4.0;
}
