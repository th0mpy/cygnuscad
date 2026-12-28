// A cactus that holds rings. Designed with Claude, an AI assistant.

/* [Cactus] */
height = 80; // [50:120]
// Width of the stem. Rings go over the arms, which are thinner.
stem = 26; // [18:40]
arm = 14; // [8:16]
ridges = 10; // [6:16]

/* [Pot] */
pot = 54; // [40:90]

/* [Hidden] */
$fn = 64;
deep = pot * 0.62;

// A ribbed column with a round top
module column(d, h) {
    module outline(s = 1) polygon([for (a = [0 : 5 : 355])
        d / 2 * s * (0.92 + 0.08 * cos(a * ridges)) * [cos(a), sin(a)]]);
    linear_extrude(h - d / 2) outline();
    for (i = [0 : 7]) translate([0, 0, h - d / 2 + d / 2 * sin(i * 90 / 8)])
        linear_extrude(d / 2 * (sin((i + 1) * 90 / 8) - sin(i * 90 / 8)) + 0.01, scale = max(0.02, cos((i + 1) * 90 / 8)) / cos(i * 90 / 8))
            outline(cos(i * 90 / 8));
}

// An arm leaves the stem at an angle, and then grows straight up
module branch(z, reach, h) translate([0, 0, z]) {
    hull() { sphere(d = arm * 0.9); translate([reach, 0, reach * 0.8]) sphere(d = arm * 0.9); }
    translate([reach, 0, reach * 0.8]) { sphere(d = arm); column(arm, h); }
}

color("#5fae7d") translate([0, 0, deep - 4]) {
    column(stem, height);
    branch(height * 0.22, stem * 0.95, height * 0.42);
    rotate(180) branch(height * 0.38, stem * 0.85, height * 0.32);
}

color("#d98a5f") {
    cylinder(deep - 8, pot * 0.36, pot * 0.46);
    translate([0, 0, deep - 10]) difference() {
        cylinder(10, d = pot);
        translate([0, 0, 7]) cylinder(4, d = pot - 6);
    }
}
