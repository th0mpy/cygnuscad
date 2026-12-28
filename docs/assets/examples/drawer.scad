// A tray that divides a drawer into compartments.

/* [Your drawer, measured inside] */
drawer_width = 240; // [80:5:400]
drawer_depth = 160; // [80:5:400]
// Height of the tray
height = 45; // [15:5:100]

/* [Compartments] */
// They are never narrower than this
smallest = 55; // [20:5:150]
// Thickness of the walls
wall = 1.6; // [0.8:0.4:4]
// How round the corners are
radius = 8; // [0:15]
// Extra room, so that it lifts out
play = 1; // [0:0.5:3]

/* [Hidden] */
$fn = 48;
w = drawer_width - 2 * play;
d = drawer_depth - 2 * play;
columns = max(1, floor((w - wall) / (smallest + wall)));
cell = (w - wall) / columns - wall;
// The front row is short, for small things. The back row is long.
rows = [0.36, 0.64];

module rounded(x, y, r)
    translate([r, r]) offset(r) square([x - 2 * r, y - 2 * r]);

module tray() difference() {
    linear_extrude(height) rounded(w, d, radius + wall);
    room = d - 3 * wall;
    for (c = [0 : columns - 1], r = [0, 1])
        translate([wall + c * (cell + wall), wall + r * (rows[0] * room + wall), wall])
            linear_extrude(height) rounded(cell, rows[r] * room, radius);
}

color("#a5dcb4") tray();
