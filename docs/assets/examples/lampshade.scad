// A lampshade woven from two sets of ribs. Designed with Claude, an AI assistant.
// Use it with an LED bulb only. Other bulbs get too hot for plastic.

/* [Shade] */
height = 150; // [80:220]
// Width at the widest point
width = 130; // [90:200]
// How many ribs run each way
ribs = 18; // [8:32]
// How far the ribs turn on their way up
twist = 90; // [20:180]
// Thickness of a rib
rib = 3.6; // [2.4:0.2:6]

/* [Lamp] */
// Width of the hole at the top for the lamp holder
holder = 42; // [20:60]

/* [Hidden] */
steps = 30;
rim = 4;

// The outline, from the bottom (0) to the top (1)
function r(t) = width / 2 * (0.62 + 0.38 * sin(t * 150 + 22));
function on(t, a) = [r(t) * cos(a), r(t) * sin(a), rib / 2 + t * (height - rib)];

module strand(turn) for (i = [0 : steps - 1])
    hull() for (t = [i, i + 1] / steps)
        translate(on(t, turn * t)) sphere(d = rib, $fn = 10);

module ring(radius, h = rim, wide = rib) rotate_extrude($fn = 120)
    translate([radius - wide / 2, 0]) square([wide, h]);

module shade() {
    for (i = [0 : ribs - 1]) rotate(i * 360 / ribs) { strand(twist); strand(-twist); }
    ring(r(0));
    translate([0, 0, height - rim]) {
        ring(r(1));
        // Four arms carry the ring for the lamp holder
        ring(holder / 2 + 3, rim, 6);
        for (a = [0 : 90 : 270]) rotate(a)
            translate([holder / 2 + 3, -3, 0]) cube([r(1) - holder / 2 - 3, 6, rim]);
    }
}

color("#ffd9a0") shade();
