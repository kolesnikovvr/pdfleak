//! Points, matrices and filled areas in page space.
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct P {
    pub x: f64,
    pub y: f64,
}

pub fn p(x: f64, y: f64) -> P {
    P { x, y }
}

/// `[a b c d e f]` as in a PDF; vectors are rows, so `m.then(n)` applies `m` first.
#[derive(Clone, Copy, Debug)]
pub struct Matrix(pub [f64; 6]);

impl Matrix {
    pub const ID: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub fn translate(x: f64, y: f64) -> Self {
        Matrix([1.0, 0.0, 0.0, 1.0, x, y])
    }

    pub fn then(&self, n: &Matrix) -> Matrix {
        let (m, n) = (&self.0, &n.0);
        Matrix([
            m[0] * n[0] + m[1] * n[2],
            m[0] * n[1] + m[1] * n[3],
            m[2] * n[0] + m[3] * n[2],
            m[2] * n[1] + m[3] * n[3],
            m[4] * n[0] + m[5] * n[2] + n[4],
            m[4] * n[1] + m[5] * n[3] + n[5],
        ])
    }

    pub fn apply(&self, q: P) -> P {
        let m = &self.0;
        p(
            q.x * m[0] + q.y * m[2] + m[4],
            q.x * m[1] + q.y * m[3] + m[5],
        )
    }

    /// Transform a direction, ignoring the translation.
    pub fn vector(&self, q: P) -> P {
        let m = &self.0;
        p(q.x * m[0] + q.y * m[2], q.x * m[1] + q.y * m[3])
    }

    pub fn scale(&self) -> f64 {
        let m = &self.0;
        (m[0] * m[3] - m[1] * m[2]).abs().sqrt()
    }

    pub fn is_finite(&self) -> bool {
        self.0.iter().all(|v| v.is_finite() && v.abs() < 1e12)
    }
}

/// A filled area: closed outlines with a winding or even-odd rule.
#[derive(Debug)]
pub struct Shape {
    outlines: Vec<Vec<P>>,
    even_odd: bool,
    pub lo: P,
    pub hi: P,
}

impl Shape {
    pub fn new(outlines: Vec<Vec<P>>, even_odd: bool) -> Self {
        let mut lo = p(f64::INFINITY, f64::INFINITY);
        let mut hi = p(f64::NEG_INFINITY, f64::NEG_INFINITY);
        for q in outlines.iter().flatten() {
            lo = p(lo.x.min(q.x), lo.y.min(q.y));
            hi = p(hi.x.max(q.x), hi.y.max(q.y));
        }
        Shape {
            outlines,
            even_odd,
            lo,
            hi,
        }
    }

    pub fn rect(x0: f64, y0: f64, x1: f64, y1: f64, m: &Matrix) -> Self {
        let corners = [p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)];
        Shape::new(vec![corners.iter().map(|c| m.apply(*c)).collect()], false)
    }

    /// The outline, if there is only one and it is simple.
    pub fn simple(&self) -> Option<&[P]> {
        match self.outlines.as_slice() {
            [one] if one.len() <= 12 => Some(one),
            _ => None,
        }
    }

    pub fn contains(&self, q: P) -> bool {
        if !(q.x >= self.lo.x && q.x <= self.hi.x && q.y >= self.lo.y && q.y <= self.hi.y) {
            return false;
        }
        let mut winding = 0i64;
        for outline in &self.outlines {
            let mut a = match outline.last() {
                Some(last) => *last,
                None => continue,
            };
            for &b in outline {
                if (a.y <= q.y) != (b.y <= q.y) {
                    let x = a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x);
                    if x > q.x {
                        winding += if b.y > a.y { 1 } else { -1 };
                    }
                }
                a = b;
            }
        }
        if self.even_odd {
            winding % 2 != 0
        } else {
            winding != 0
        }
    }
}

/// Clip areas, all of which apply.
pub struct Clip {
    pub shape: Shape,
    pub parent: Option<Rc<Clip>>,
    pub depth: usize,
}

pub fn inside_clip(clip: &Option<Rc<Clip>>, q: P) -> bool {
    let mut node = clip;
    while let Some(c) = node {
        if !c.shape.contains(q) {
            return false;
        }
        node = &c.parent;
    }
    true
}

/// A path under construction, already in page space.
#[derive(Default, Clone)]
pub struct Path {
    pub outlines: Vec<Vec<P>>,
    pub closed: Vec<bool>,
    pub points: usize,
}

impl Path {
    pub fn move_to(&mut self, q: P) {
        self.outlines.push(vec![q]);
        self.closed.push(false);
        self.points += 1;
    }

    pub fn line_to(&mut self, q: P) {
        if self.closed.last() == Some(&true) {
            let start = self.outlines.last().and_then(|o| o.first()).copied();
            self.move_to(start.unwrap_or(q));
        }
        match self.outlines.last_mut() {
            Some(outline) => {
                outline.push(q);
                self.points += 1;
            }
            None => self.move_to(q),
        }
    }

    pub fn curve_to(&mut self, b: P, c: P, d: P) {
        let a = self.current().unwrap_or(b);
        for i in 1..=8 {
            let t = f64::from(i) / 8.0;
            let s = 1.0 - t;
            let (k0, k1, k2, k3) = (s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t);
            self.line_to(p(
                k0 * a.x + k1 * b.x + k2 * c.x + k3 * d.x,
                k0 * a.y + k1 * b.y + k2 * c.y + k3 * d.y,
            ));
        }
    }

    pub fn close(&mut self) {
        if let Some(closed) = self.closed.last_mut() {
            *closed = true;
        }
    }

    pub fn current(&self) -> Option<P> {
        let outline = self.outlines.last()?;
        if self.closed.last() == Some(&true) {
            outline.first().copied()
        } else {
            outline.last().copied()
        }
    }
}
