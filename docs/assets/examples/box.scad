// A box with a screw-on lid for a circuit board.

/* [Your board] */
board_length = 70; // [30:150]
board_width = 50; // [20:100]
// Height of the tallest part on it
parts = 18; // [5:50]

/* [Opening for the plug] */
plug_width = 12; // [0:30]
plug_height = 7; // [3:15]

/* [Box] */
wall = 2; // [1.2:0.4:4]
// Holes for the lid's screws
screw = 2.6; // [2:0.1:4]
// How far above the box you see the lid. When exported, it lies next to the box.
lift = 26; // [0:60]

/* [Hidden] */
$fn = 40;
post = screw + 2 * 2.2;
side = post + 1;                    // room for the posts beside the board
l = board_length + 2 * side;
w = board_width + 3;
h = parts + 7;
r = 4;

module slab(x, y, z, r = r)
    linear_extrude(z) offset(r) square([x - 2 * r, y - 2 * r], center = true);

module corners() for (x = [-1, 1], y = [-1, 1])
    translate([x * (l - post) / 2, y * (w - post) / 2]) children();

module box() difference() {
    union() {
        difference() {
            slab(l + 2 * wall, w + 2 * wall, h + wall);
            translate([0, 0, wall]) slab(l, w, h + 1, r - wall);
        }
        corners() cylinder(h + wall, d = post);
        // Two ledges that hold the board off the floor
        for (x = [-1, 1]) translate([x * (board_length / 2 - 2), 0, wall + 2])
            cube([4, board_width * 0.6, 4], center = true);
    }
    corners() translate([0, 0, wall + 3]) cylinder(h, d = screw);
    if (plug_width > 0) translate([0, -w / 2, wall + 6 + plug_height / 2])
        cube([plug_width, 4 * wall, plug_height], center = true);
}

module lid() difference() {
    slab(l + 2 * wall, w + 2 * wall, wall + 0.8);
    corners() translate([0, 0, -1]) cylinder(wall + 3, d = screw + 0.6);
    // Slots that let the warm air out
    n = floor(board_length * 0.6 / 6);
    for (i = [0 : n - 1]) translate([(i - (n - 1) / 2) * 6, 0, -1])
        linear_extrude(wall + 3) hull() for (y = [-1, 1])
            translate([0, y * board_width * 0.22]) circle(d = 2.4);
}

color("#8fb4e8") box();
color("#eef3fb") if ($preview) translate([0, 0, h + wall + lift]) lid();
    else translate([0, w + 2 * wall + 8, 0]) lid();

// The board is only shown while you design. It isn't printed.
if ($preview) color("#3f9a6b") translate([0, 0, wall + 4.8])
    cube([board_length, board_width, 1.6], center = true);
