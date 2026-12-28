// An octopus that holds pens. Designed with Claude, an AI assistant.

/* [Octopus] */
arms = 8; // [5:12]
// How far the arms reach
reach = 82; // [40:120]
// How much the arms curl
curl = 65; // [0:180]

/* [Pen cup] */
cup = 64; // [45:90]
height = 95; // [70:130]
wall = 3; // [2:6]

/* [Hidden] */
$fn = 96;

// A point on an arm, t from 0 (body) to 1 (tip).
// The arms sit a little below the table, and what is below gets cut off.
// So they lie flat, and print without supports.
function point(t) = let (
        r = cup * 0.3 + reach * t * (1 - 0.18 * t),
        a = curl * pow(t, 1.8) - 17 * sin(t * 330))
    [r * cos(a), r * sin(a), thick(t) * 0.7];
function thick(t) = 10 * pow(1 - t, 0.9) + 2.6;

module arm(steps = 40) for (i = [0 : steps - 1])
    hull() for (t = [i / steps, (i + 1) / steps])
        translate(point(t)) sphere(thick(t), $fn = 32);

// The body: a bulb that is open at the top. With d, the space inside it.
module bulb(d = 0) rotate_extrude() polygon([
    [0, d], for (a = [0 : 4 : 180])
        [(cup / 2) * (0.8 + 0.28 * pow(sin(a * 0.95), 2)) - d, d + (height - d) * a / 180],
    if (d > 0) [(cup / 2) * 0.81 - d, height + 1],
    [0, height + (d > 0 ? 1 : 0)]]);

// An eye keeps out of the cup, so that no pen gets caught on it.
module eye(side) difference() {
    rotate(side * 27 - 90) translate([cup * 0.5, 0, height * 0.55]) {
        color("white") sphere(8);
        color("#141826") translate([4.6, 0, 1]) sphere(4.6);
    }
    bulb(wall - 0.6);
}

color("#ff8f6b") difference() {
    union() {
        bulb();
        for (i = [0 : arms - 1]) rotate((i + 0.5) * 360 / arms) arm();
    }
    bulb(wall);
    translate([0, 0, -50]) cube([500, 500, 100], center = true);
}
eye(-1);
eye(1);
