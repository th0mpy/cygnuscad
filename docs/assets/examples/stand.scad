// A phone stand with a slot for the charging cable.

/* [Your phone] */
// How thick the phone is, with its case
phone = 11; // [7:0.5:18]
// How far it leans: 90 is upright
angle = 65; // [50:80]

/* [Stand] */
width = 68; // [40:100]
// Height of the back rest
back = 95; // [60:140]
// Thickness of the material
wall = 5; // [3:8]
// Width of the cable slot
cable = 14; // [0:20]

/* [Hidden] */
$fn = 48;
lip = 12;
shelf = phone + wall + 1;
along = [cos(angle), sin(angle)];       // up the back rest
out = [-sin(angle), cos(angle)];        // from the back rest towards you
heel = [0, wall / 2 + 10];

module bar(a, b) hull() { translate(a) circle(d = wall); translate(b) circle(d = wall); }

module outline() {
    front = heel + shelf * out;
    top = heel + back * along;
    foot = [top[0] + 6, wall / 2];
    toe = [front[0], wall / 2];
    bar(heel, top);                     // back rest
    bar(heel, front);                   // shelf
    bar(front, front + lip * along);    // lip
    bar(toe, foot);                     // floor
    bar(heel, [heel[0], wall / 2]);     // front leg
    bar(heel + back * 0.62 * along, foot);  // back leg
}

module stand() difference() {
    linear_extrude(width) outline();
    // The slot runs through the lip, the shelf and the start of the back rest.
    translate([-60, wall + 1, (width - cable) / 2]) cube([60 + heel[0] + 16, heel[1] + 34, cable]);
}

// While you design, it stands. When exported, it lies on its side to print.
color("#8fb4e8") if ($preview) translate([0, width / 2, 0]) rotate([90, 0, 0]) stand();
    else stand();

// The phone is only shown while you design. It isn't printed.
if ($preview) color("#2b3350")
    translate([heel[0], 0, heel[1]]) rotate([0, -angle, 0])
        translate([wall / 2 + 0.3, -36, wall / 2 + 0.3]) cube([150, 72, phone]);
