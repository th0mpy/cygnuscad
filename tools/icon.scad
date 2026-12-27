// The Cygnus CAD logo "Starlight", the dark version: a few cold stars in black mist.
// Look at it from the top, and look twice: the mist hides a swan.

/* [Stars] */
line = 0.3;      // [0.1:0.05:2]
star = 0.85;     // [0.3:0.05:4]
flare = 11;      // [0:0.5:20]
glow = 6;        // [1:0.5:12]
dust = 110;      // [0:1:300]
/* [Mist] */
mist = 0.7;      // [0:0.05:1]
// How clearly the swan shows. 0 hides it completely.
swan = 0.18;     // [0:0.02:1]
seed = 11;       // [1:1:50]
/* [Colors] */
sky = "#0a0b10";
deep = "#1c2f86";
violet = "#35256e";
blue = "#5b95ff";
rays = "#cfe2ff";
white = "#ffffff";

$fn = 40;
unit = 1.02;

// Each star: where it is, and how large.
middle = [[0, 0], 1.25];
head = [[0, 33], 1.2];
neck = [[0, 16.5], 0.8];
tail = [[0, -20], 1];
left = [[-34, 8], 0.7];
right = [[34, 9.5], 1.05];

function at(s) = (s[0] - [0, 6.5]) * unit;
function mix(a, b, t) = a + (b - a) * t;
function bezier(a, b, c, d, n = 10) = [for (i = [0:n - 1]) let (t = i / n, s = 1 - t)
    s*s*s * a + 3*s*s*t * b + 3*s*t*t * c + t*t*t * d];

// The right half of the swan, from the beak to the tail. It flies up.
half = concat(
    bezier([0, 38], [0.6, 36.5], [2.2, 35], [2.1, 32.8]),
    bezier([2.1, 32.8], [2, 29], [1.3, 24], [1.6, 18]),
    bezier([1.6, 18], [1.8, 13], [3, 10], [6, 9.5]),
    bezier([6, 9.5], [16, 15], [27, 17], [38, 9]),
    bezier([38, 9], [31, 5], [22, -2], [14, -5]),
    bezier([14, -5], [9, -7], [5, -9], [3.6, -12]),
    bezier([3.6, -12], [5, -17], [6, -20], [6.5, -23]),
    bezier([6.5, -23], [4, -25], [2, -25.5], [0, -25.5])
);
outline = [for (p = concat(half, [for (i = [len(half) - 1:-1:1]) [-half[i][0], half[i][1]]])) at([p])];
// A flat shape at height z.
module layer(z, c, a = 1) color(c, a) translate([0, 0, z]) linear_extrude(0.001) children();

module plate() offset(22.5) square(55, center = true);

// A soft spot of light: faint discs on top of each other.
module light(p, r, z, c, strength, n = 6) {
    for (i = [1:n]) layer(z + i * 0.002, c, min(1, strength * 2 * i / n / n)) intersection() {
        translate(p) circle(r * (1 - (i - 1) / n));
        plate();
    }
}

// Large clouds that thin out toward the edge, broken up by darkness.
module clouds() {
    r = rands(0, 1, 90 * 5, seed);
    for (i = [0:89]) {
        p = [mix(-42, 42, r[5 * i]), mix(-26, 26, r[5 * i + 1] * 0.5 + r[5 * i + 2] * 0.5)];
        dark = r[5 * i + 3] < 0.35;
        light(p, mix(5, 14, r[5 * i + 4]), 0.1 + i * 0.02, dark ? sky : r[5 * i + 3] > 0.8 ? violet : deep, dark ? 0.5 : mist * 0.55);
    }
}

// The swan is an edge of light that fades toward its middle. The light comes from above.
module ghost() {
    n = 14;
    for (i = [1:n]) layer(2 + i * 0.02, blue, swan * 0.11) difference() {
        offset(0.5 * (1 - i / n)) polygon(outline);
        translate([0, -i * 0.42]) offset(-i * 0.1) polygon(outline);
    }
}

// A ray of light, pointed at both ends.
module ray(length, width) polygon(concat(
    [for (t = [-1:0.1:1]) [t * length, width * pow(1 - abs(t), 2)]],
    [for (t = [1:-0.1:-1]) [t * length, -width * pow(1 - abs(t), 2)]]));

module shine(s) {
    r = star * s[1];
    light(at(s), r * glow, 9, blue, 1.1, 16);
    layer(9.2, rays, 0.55) translate(at(s)) ray(r * flare, r * 0.22);
    layer(9.2, white, 0.9) translate(at(s)) {
        ray(r * flare * 0.45, r * 0.35);
        rotate(90) ray(r * flare * 0.5, r * 0.25);
    }
    layer(9.4, white) translate(at(s)) circle(r);
}

module beam(a, b, w) hull() {
    translate(at(a)) circle(w / 2);
    translate(at(b)) circle(w / 2);
}

module beams(w) {
    beam(tail, head, w);
    beam(left, middle, w);
    beam(middle, right, w);
}

color(sky) translate([0, 0, -3]) linear_extrude(3) plate();
clouds();
ghost();
for (i = [0:1:dust - 1]) {
    r = rands(0, 1, 4, seed * 100 + i);
    layer(8.5, rays, 0.15 + pow(r[3], 3) * 0.75) translate([r[0] - 0.5, r[1] - 0.5] * 92) circle(0.08 + pow(r[2], 4) * 0.2, $fn = 10);
}
for (i = [1:4]) layer(8.7 + i * 0.02, blue, 0.1) beams(line * (1 + (5 - i) * 1.1));
layer(8.9, rays, 0.85) beams(line);
for (s = [head, neck, tail, left, right, middle]) shine(s);
