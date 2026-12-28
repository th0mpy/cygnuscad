// A rocket that keeps coins. Designed with Claude, an AI assistant.
// The coins come out at the bottom, through a hole for a cork.

/* [Rocket] */
height = 150; // [100:220]
width = 62; // [45:90]
fins = 3; // [3:6]
wall = 2.4; // [1.6:0.4:4]

/* [Coins] */
// The largest coin: across and thick
coin = 27; // [18:40]
slot = 3.4; // [2:0.2:6]

/* [Hidden] */
$fn = 96;
lift = 16;                          // the body stands this high on its fins
cork = coin + 3;                    // wide enough for the largest coin

// The outline of the body, from the bottom (0) to the tip (1)
function r(t) = width / 2 * (t < 0.35 ? 0.72 + 0.28 * sin(t / 0.35 * 90) : pow(cos((t - 0.35) / 0.65 * 90), 0.72));
module body(d = 0) rotate_extrude() polygon([
    [0, d * 1.2], for (i = [0 : 60]) let (t = i / 60)
        [max(0, r(t) - d), d * 1.2 + t * (height - d * 3.4)], [0, height - d * 2.2]]);

module fin() rotate([90, 0, 0]) linear_extrude(4, center = true) polygon([
    [width * 0.30, 4], [width * 0.47, height * 0.36], [width * 0.80, height * 0.10],
    [width * 0.86, -lift], [width * 0.70, -lift], [width * 0.55, -2]]);

module porthole() translate([0, -width / 2, height * 0.5]) rotate([90, 0, 0]) children();

translate([0, 0, lift]) {
    color("#eef3fb") difference() {
        body();
        body(wall);
        translate([0, 0, -1]) cylinder(10, d = cork);
        // The slot for the coins is at the back
        translate([-coin / 2 - 1, 0, height * 0.62]) cube([coin + 2, width, slot]);
    }
    color("#dc6432") for (i = [0 : fins - 1]) rotate(i * 360 / fins + 90) difference() {
        fin();
        rotate(-i * 360 / fins - 90) body(wall / 2);
    }
    color("#8fb4e8") difference() {
        intersection() {
            porthole() translate([0, 0, -12]) cylinder(16, d = 24);
            body(-1.6);
        }
        body(wall / 2);
    }
}
