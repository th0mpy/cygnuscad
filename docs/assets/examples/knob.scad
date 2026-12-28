// A replacement knob for a shaft with one flat side, as on ovens and amplifiers.

/* [The shaft] */
shaft = 6; // [3:0.1:12]
// From the flat side to the round side opposite
flat = 4.6; // [2:0.1:12]
// How deep the shaft goes in
depth = 14; // [5:25]
// Extra room, so that it slides on
play = 0.2; // [0:0.05:0.6]

/* [Knob] */
size = 40; // [20:70]
height = 20; // [10:40]
// How many grooves for your fingers
grooves = 14; // [0:30]

/* [Hidden] */
$fn = 96;
top = 2;        // never less material than this above the shaft
round = 2.5;

module grip() difference() {
    // Rounded at the top
    hull() {
        cylinder(height - round, d = size);
        translate([0, 0, height - round])
            rotate_extrude() translate([size / 2 - round, 0]) circle(round);
    }
    if (grooves > 0) for (i = [0 : grooves - 1]) rotate((i + 0.5) * 360 / grooves)
        translate([size / 2 + size * 0.035, 0, 5]) cylinder(height, d = size * 0.13, $fn = 32);
}

module bore() intersection() {
    translate([0, 0, -1]) cylinder(min(depth, height - top) + 1, d = shaft + play);
    translate([-shaft, -shaft, -1]) cube([2 * shaft, shaft + flat + play / 2 - shaft / 2, height]);
}

module knob() difference() {
    color("#eef3fb") difference() {
        grip();
        bore();
    }
    color("#dc6432") pointer();
}

// The line that shows where the knob points, a groove in the top.
module pointer() translate([-1.25, size * 0.12, height - 1]) cube([2.5, size * 0.27, 2]);

knob();
