// A headphone hook that slides onto the edge of a desk. No screws, no glue.

/* [Your desk] */
// How thick the desk top is
desk = 25; // [10:45]

/* [Hook] */
// How far it reaches onto the desk
grip = 55; // [35:80]
// Room for the headband
opening = 45; // [30:70]
// Space to get the headband in
drop = 24; // [15:40]
// Width of the hook
width = 32; // [15:50]
// Thickness of the material
wall = 6; // [4:10]
// Extra room, so that it slides on
play = 0.4; // [0:0.1:1]

/* [Hidden] */
$fn = 64;
gap = desk + play;

// A rounded bar through a list of points.
module bar(points)
    for (i = [1 : len(points) - 1])
        hull() for (p = [points[i - 1], points[i]])
            translate(p) circle(d = wall);

// The outline from the side. The desk lies between the two long arms.
module outline() {
    low = -wall / 2;
    high = gap + wall / 2;
    bar([[-grip, high], [low + wall, high], [low + wall, low]]);
    bar([[-grip, low], [low + wall, low]]);
    // The hook hangs below: a half ring with a raised tip.
    r = (opening + wall) / 2;
    turn = low - drop - wall;
    bar([[low + wall, low], [low + wall, turn]]);
    translate([low + wall - r, turn]) {
        intersection() {
            difference() { circle(r + wall / 2); circle(r - wall / 2); }
            translate([-r - wall, -r - wall]) square([2 * (r + wall), r + wall]);
        }
        translate([-r, 0]) circle(d = wall);
    }
}

module hook() linear_extrude(width) outline();

// While you design, it hangs on the desk. When exported, it lies on its side to print.
color("#ffa878") if ($preview) translate([0, width / 2, 0]) rotate([90, 0, 0]) hook();
    else hook();

// The desk is only shown while you design. It isn't printed.
if ($preview) color("#56617f")
    translate([-grip - 60, -60, play / 2]) cube([grip + 60, 120, desk]);
