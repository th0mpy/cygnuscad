//! Curves, and the `d` attribute of paths.

use super::parse::{number, tokens};
use super::{Pen, Points};
use crate::vector::V2;
use cygnus_core::math::{atan2, cos, sin};

const COMMANDS: &str = "-zmlcqahvstZMLCQAHVST";

fn arguments(command: char) -> usize {
    match command.to_ascii_lowercase() {
        'z' => 0,
        'h' | 'v' => 1,
        'm' | 'l' | 't' => 2,
        'q' | 's' => 4,
        'c' => 6,
        'a' => 7,
        _ => usize::MAX,
    }
}

/// Splits "1.2.3" into "1.2" and ".3".
fn split_dots(text: &str) -> Vec<String> {
    if text.matches('.').count() < 2 {
        return vec![text.into()];
    }
    let mut out = Vec::new();
    let mut part = String::new();
    let mut dot = false;
    for token in tokens(text, "", ".") {
        part += token;
        if token == "." {
            dot = true;
        } else if dot {
            out.push(std::mem::take(&mut part));
        }
    }
    out
}

enum Token {
    Command(char),
    Number(f64),
}

fn scan(data: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut sign = "";
    // The part of a number up to its "e".
    let mut mantissa = String::new();
    for text in tokens(data, " ,", COMMANDS).into_iter().flat_map(split_dots) {
        if text == "-" {
            sign = "-";
        } else if text.len() == 1 && COMMANDS.contains(&text) {
            out.extend(text.chars().map(Token::Command));
        } else {
            let text = format!("{}{sign}{text}", std::mem::take(&mut mantissa));
            sign = "";
            if text.ends_with(['e', 'E']) {
                mantissa = text;
            } else {
                out.push(Token::Number(number(&text)));
            }
        }
    }
    out
}

/// What the last command was, for those that continue a curve smoothly.
#[derive(PartialEq)]
enum Last {
    Cubic,
    Quadratic,
    Other,
}

fn is_open(path: &Points) -> bool {
    let (a, b) = (path[0], path[path.len() - 1]);
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() > 0.1
}

pub fn draw(data: &str, pen: &Pen) -> Vec<Points> {
    let mut done: Vec<Points> = Vec::new();
    let mut path = Points::new();
    // The current point, and the last control point.
    let (mut at, mut control) = ([0.0; 2], [0.0; 2]);
    let mut last = Last::Other;
    let mut command = ' ';
    let mut args = Vec::new();
    let mut closed = false;
    for token in scan(data) {
        match token {
            Token::Command(c) => {
                command = c;
                args.clear();
            }
            Token::Number(x) => args.push(x),
        }
        // Numbers after "z" close the path again.
        let kind = command.to_ascii_lowercase();
        if args.len() < arguments(command) {
            continue;
        }
        let from = if command.is_ascii_lowercase() { at } else { [0.0; 2] };
        let point = |i: usize| [from[0] + args[i], from[1] + args[i + 1]];
        let mirrored = |smooth: bool| if smooth { [2.0 * at[0] - control[0], 2.0 * at[1] - control[1]] } else { at };
        let mut now = Last::Other;
        match kind {
            'z' => {
                if let Some(first) = path.first().copied() {
                    path.push(first);
                    at = first;
                }
                done.push(std::mem::take(&mut path));
                closed = true;
            }
            'm' => {
                let to = point(0);
                if !path.is_empty() {
                    let old = std::mem::take(&mut path);
                    done.extend(if is_open(&old) { pen.stroke(&old) } else { vec![old] });
                }
                path.push(to);
                at = to;
                // More points draw lines.
                command = if command == 'm' { 'l' } else { 'L' };
            }
            'l' => {
                at = point(0);
                path.push(at);
            }
            'h' => {
                at[0] = from[0] + args[0];
                path.push(at);
            }
            'v' => {
                at[1] = from[1] + args[0];
                path.push(at);
            }
            'c' | 's' => {
                let first = if kind == 'c' { point(0) } else { mirrored(last == Last::Cubic) };
                let i = args.len() - 4;
                let to = point(i + 2);
                control = point(i);
                pen.curve(&mut path, &[at, first, control, to]);
                at = to;
                now = Last::Cubic;
            }
            'q' | 't' => {
                let to = point(args.len() - 2);
                control = if kind == 'q' { point(0) } else { mirrored(last == Last::Quadratic) };
                pen.curve(&mut path, &[at, control, to]);
                at = to;
                now = Last::Quadratic;
            }
            _ => {
                let to = point(5);
                let arc = Arc { r: [args[0].abs(), args[1].abs()], turn: args[2], large: args[3] > 0.5, sweep: args[4] > 0.5 };
                pen.arc(&mut path, at, to, &arc);
                at = to;
            }
        }
        last = now;
        args.clear();
    }
    done.push(path);
    while done.last().is_some_and(|p| p.is_empty()) {
        done.pop();
    }
    // Once anything is closed, the rest counts as closed as well.
    if !closed && done.last().is_some_and(is_open) {
        let open = done.pop().unwrap_or_default();
        done.extend(pen.stroke(&open));
    }
    done
}

/// Part of an ellipse.
pub struct Arc {
    r: V2,
    /// How far the ellipse itself is turned.
    turn: f64,
    large: bool,
    sweep: bool,
}

/// From the first direction to the second, between 0 and 360 degrees.
fn angle_between(u: V2, v: V2) -> f64 {
    let angle = atan2(v[1], v[0]) - atan2(u[1], u[0]);
    if angle < 0.0 { angle + 360.0 } else { angle }
}

impl Pen {
    /// A Bézier curve without its first point.
    fn curve(&self, path: &mut Points, controls: &[V2]) {
        let degree = controls.len() - 1;
        let n = self.curve_segments(controls);
        let weights: &[f64] = if degree == 2 { &[1.0, 2.0, 1.0] } else { &[1.0, 3.0, 3.0, 1.0] };
        for i in 1..=n {
            let a = i as f64 * (1.0 / n as f64);
            let mut p = [0.0; 2];
            for (k, c) in controls.iter().enumerate() {
                let w = weights[k] * (1.0 - a).powi((degree - k) as i32) * a.powi(k as i32);
                p = [p[0] + c[0] * w, p[1] + c[1] * w];
            }
            path.push(p);
        }
    }

    /// As many as an arc of the same length that turns as far would have.
    fn curve_segments(&self, controls: &[V2]) -> i32 {
        if self.is_default() {
            return 20;
        }
        let edges = controls.windows(2).map(|w| [w[1][0] - w[0][0], w[1][1] - w[0][1]]);
        let length = |d: V2| d[0].hypot(d[1]);
        let edges: Vec<V2> = edges.filter(|d| length(*d) != 0.0).collect();
        let turning: f64 = edges
            .windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                atan2(a[0] * b[1] - a[1] * b[0], a[0] * b[0] + a[1] * b[1]).abs()
            })
            .sum();
        let (a, b) = (controls[0], controls[controls.len() - 1]);
        let around: f64 = edges.iter().map(|d| length(*d)).sum();
        let length = (length([b[0] - a[0], b[1] - a[1]]) + around) / 2.0 * self.scale;
        if turning < 1e-6 || length <= 0.0 {
            return 1;
        }
        self.quality.segments(length / turning.to_radians(), turning).unwrap_or(1)
    }

    /// See the notes on elliptical arcs in the SVG specification.
    fn arc(&self, path: &mut Points, from: V2, to: V2, arc: &Arc) {
        let [mut rx, mut ry] = arc.r;
        if from == to {
            return;
        }
        if rx == 0.0 || ry == 0.0 {
            path.push(to);
            return;
        }
        let (c, s) = (cos(arc.turn), sin(arc.turn));
        let (dx, dy) = ((from[0] - to[0]) / 2.0, (from[1] - to[1]) / 2.0);
        let (x, y) = (c * dx + s * dy, -s * dx + c * dy);
        let d = (x * x) / (rx * rx) + (y * y) / (ry * ry);
        if d > 1.0 {
            rx *= d.sqrt();
            ry *= d.sqrt();
        }
        let below = rx * rx * y * y + ry * ry * x * x;
        let above = (rx * rx * ry * ry - below).max(0.0);
        let k = (above / below).sqrt() * if arc.large == arc.sweep { -1.0 } else { 1.0 };
        let (mx, my) = (k * rx * y / ry, k * -ry * x / rx);
        let center = [c * mx - s * my + (from[0] + to[0]) / 2.0, s * mx + c * my + (from[1] + to[1]) / 2.0];
        let u = [(x - mx) / rx, (y - my) / ry];
        let v = [(-x - mx) / rx, (-y - my) / ry];
        let start = angle_between([1.0, 0.0], u);
        let mut delta = angle_between(u, v);
        if !arc.sweep {
            delta -= 360.0;
        }
        let steps = if self.is_default() {
            (delta.abs() * 10.0 / 180.0 + 4.0) as i32
        } else {
            self.quality.segments(rx.max(ry) * self.scale, delta).unwrap_or(1)
        };
        for i in 0..=steps {
            let a = start + delta * i as f64 / steps as f64;
            let (px, py) = (cos(a) * rx, sin(a) * ry);
            path.push([c * px - s * py + center[0], s * px + c * py + center[1]]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_run_together() {
        let numbers: Vec<f64> = scan("M1-2.5.5,1e-3 -4E2")
            .iter()
            .filter_map(|t| match t {
                Token::Number(x) => Some(*x),
                Token::Command(_) => None,
            })
            .collect();
        assert_eq!(numbers, [1.0, -2.5, 0.5, 0.001, -400.0]);
    }
}
