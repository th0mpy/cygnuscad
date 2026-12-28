// Joins two hoses of different widths, for a vacuum cleaner or a saw.
// Both hoses slide over the outside of the adapter.

/* [Your hoses, measured inside] */
small = 32; // [15:0.5:80]
large = 50; // [15:0.5:120]

/* [Adapter] */
// How far each hose slides on
sleeve = 35; // [15:60]
// Thickness of the wall
wall = 2.4; // [1.2:0.4:5]
// Each end narrows by this much, so that the hose jams tight
taper = 0.8; // [0:0.1:2]

/* [Hidden] */
$fn = 144;
// 45 degrees at most, so that it prints without supports
cone = max(12, abs(large - small) / 2 + 4);
stop = 2.5;

// The outside, or with an inset the inside.
module shape(inset = 0) {
    a = large / 2 - inset;
    b = small / 2 - inset;
    rotate_extrude() polygon([
        [0, 0], [a - taper / 2, 0], [a, sleeve],
        if (inset == 0) each [[a + stop, sleeve + stop], [a + stop, sleeve + stop + 3]],
        [a, sleeve + 2 * stop + 3], [b, sleeve + 2 * stop + 3 + cone],
        [b - taper / 2, 2 * sleeve + 2 * stop + 3 + cone], [0, 2 * sleeve + 2 * stop + 3 + cone]]);
}

module adapter() difference() {
    shape();
    shape(wall);
    total = 2 * sleeve + 2 * stop + 3 + cone;
    translate([0, 0, -1]) cylinder(1.01, r = large / 2 - taper / 2 - wall);
    translate([0, 0, total - 0.01]) cylinder(1, r = small / 2 - taper / 2 - wall);
}

color("#c4b2ff") adapter();
