// A twisted planter with a drip tray.

/* [Planter] */
// Height of the pot
height = 95; // [50:160]
// Width at the rim
width = 100; // [60:140]
// How many ribs run around it
ribs = 18; // [6:32]
// How far the ribs turn
twist = 50; // [0:120]
// Thickness of the wall
wall = 3; // [1.6:0.2:6]

/* [Tray] */
tray = true;

/* [Hidden] */
$fn = 144;
base = 0.68;

// The outline: a circle with soft waves.
module outline(r, depth = 2.6) {
    polygon([for (a = [0:2:358])
        (r + depth * cos(a * ribs)) * [cos(a), sin(a)]]);
}

module body(r, h)
    linear_extrude(h, twist = twist, scale = 1 / base, slices = 90)
        outline(r * base);

module pot() difference() {
    body(width / 2, height);
    translate([0, 0, wall])
        cylinder(height, width / 2 * base - wall - 2, width / 2 - wall - 2);
    for (a = [0:60:300]) rotate(a)      // holes for the water
        translate([width / 6, 0, -1]) cylinder(wall + 2, d = 6);
}

module dish() difference() {
    cylinder(12, width * 0.42, width * 0.47);
    translate([0, 0, wall]) cylinder(12, width * 0.42 - wall, width * 0.47 - wall);
}

color("#8fb4e8") translate([0, 0, tray ? wall + 0.4 : 0]) pot();
if (tray) color("#eef3fb") dish();
