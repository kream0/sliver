//! Filled polygons for `Canvas2D`: clip to the canvas, then cut into triangles. Each triangle
//! carries a mask of its edges on the polygon outline (bit 0: a-b, bit 1: b-c, bit 2: c-a): only
//! those get an anti-aliased edge, so the inner cuts leave no seam.

use crate::layout::LayoutBox;

pub(crate) type Pt = (f32, f32);
pub(crate) type Tri = ([Pt; 3], u8);

/// Above this many corners a polygon that is not convex is filled as a fan around its centroid,
/// which is exact for star-shaped outlines (blobs, rosettes, radial plots).
const EAR_LIMIT: usize = 96;

fn cross(a: Pt, b: Pt, c: Pt) -> f32 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

fn signed_area(p: &[Pt]) -> f32 {
    let n = p.len();
    (0..n).map(|i| p[i].0 * p[(i + 1) % n].1 - p[(i + 1) % n].0 * p[i].1).sum::<f32>() * 0.5
}

/// Drops repeated corners and corners on a straight run.
fn clean(pts: &[Pt]) -> Vec<Pt> {
    let mut q: Vec<Pt> = Vec::with_capacity(pts.len());
    for &p in pts {
        if q.last().is_none_or(|l: &Pt| (l.0 - p.0).abs() > 0.01 || (l.1 - p.1).abs() > 0.01) {
            q.push(p);
        }
    }
    while q.len() > 1 && (q[0].0 - q[q.len() - 1].0).abs() <= 0.01 && (q[0].1 - q[q.len() - 1].1).abs() <= 0.01 {
        q.pop();
    }
    let mut changed = true;
    while changed && q.len() >= 3 {
        changed = false;
        let n = q.len();
        for i in 0..n {
            let (a, b, c) = (q[(i + n - 1) % n], q[i], q[(i + 1) % n]);
            let span = ((c.0 - a.0).powi(2) + (c.1 - a.1).powi(2)).sqrt().max(1e-3);
            if (cross(a, b, c) / span).abs() < 0.02 {
                q.remove(i);
                changed = true;
                break;
            }
        }
    }
    q
}

/// Sutherland-Hodgman against the canvas rectangle.
pub(crate) fn clip_polygon(pts: &[Pt], c: LayoutBox) -> Vec<Pt> {
    let (x0, y0, x1, y1) = (c.x, c.y, c.x + c.width, c.y + c.height);
    if pts.iter().all(|p| p.0 >= x0 && p.0 <= x1 && p.1 >= y0 && p.1 <= y1) {
        return pts.to_vec();
    }
    let mut out = pts.to_vec();
    let sides: [(fn(Pt, f32) -> bool, fn(Pt, Pt, f32) -> Pt, f32); 4] = [
        (|p, v| p.0 >= v, |a, b, v| (v, a.1 + (b.1 - a.1) * (v - a.0) / (b.0 - a.0)), x0),
        (|p, v| p.0 <= v, |a, b, v| (v, a.1 + (b.1 - a.1) * (v - a.0) / (b.0 - a.0)), x1),
        (|p, v| p.1 >= v, |a, b, v| (a.0 + (b.0 - a.0) * (v - a.1) / (b.1 - a.1), v), y0),
        (|p, v| p.1 <= v, |a, b, v| (a.0 + (b.0 - a.0) * (v - a.1) / (b.1 - a.1), v), y1),
    ];
    for (inside, cut, v) in sides {
        let input = std::mem::take(&mut out);
        let n = input.len();
        for i in 0..n {
            let (cur, prev) = (input[i], input[(i + n - 1) % n]);
            match (inside(cur, v), inside(prev, v)) {
                (true, true) => out.push(cur),
                (true, false) => {
                    out.push(cut(prev, cur, v));
                    out.push(cur);
                }
                (false, true) => out.push(cut(prev, cur, v)),
                (false, false) => {}
            }
        }
        if out.len() < 3 {
            return Vec::new();
        }
    }
    out
}

/// Triangles that cover the polygon (even when its outline crosses itself, approximately).
pub(crate) fn triangulate(pts: &[Pt]) -> Vec<Tri> {
    let p = clean(pts);
    let n = p.len();
    if n < 3 {
        return Vec::new();
    }
    let area = signed_area(&p);
    if area.abs() < 0.05 {
        return Vec::new();
    }
    let s = area.signum();
    let outline = |i: usize, j: usize| (i + 1) % n == j || (j + 1) % n == i;
    let tri = |i: usize, j: usize, k: usize| -> Tri {
        let mask = u8::from(outline(i, j)) | (u8::from(outline(j, k)) << 1) | (u8::from(outline(k, i)) << 2);
        ([p[i], p[j], p[k]], mask)
    };

    if (0..n).all(|i| cross(p[i], p[(i + 1) % n], p[(i + 2) % n]) * s >= 0.0) {
        return (1..n - 1).map(|i| tri(0, i, i + 1)).collect();
    }
    if n > EAR_LIMIT {
        let (mut cx, mut cy) = (0.0, 0.0);
        for i in 0..n {
            let (a, b) = (p[i], p[(i + 1) % n]);
            let w = a.0 * b.1 - b.0 * a.1;
            cx += (a.0 + b.0) * w;
            cy += (a.1 + b.1) * w;
        }
        let c = (cx / (6.0 * area), cy / (6.0 * area));
        return (0..n).map(|i| ([c, p[i], p[(i + 1) % n]], 0b010)).collect();
    }

    let inside = |q: Pt, a: Pt, b: Pt, c: Pt| cross(a, b, q) * s >= 0.0 && cross(b, c, q) * s >= 0.0 && cross(c, a, q) * s >= 0.0;
    let mut v: Vec<usize> = (0..n).collect();
    let mut out = Vec::with_capacity(n - 2);
    while v.len() > 3 {
        let m = v.len();
        let ear = (0..m).find(|&k| {
            let (i0, i1, i2) = (v[(k + m - 1) % m], v[k], v[(k + 1) % m]);
            cross(p[i0], p[i1], p[i2]) * s > 0.0
                && !v.iter().any(|&j| j != i0 && j != i1 && j != i2 && inside(p[j], p[i0], p[i1], p[i2]))
        });
        match ear {
            Some(k) => {
                out.push(tri(v[(k + m - 1) % m], v[k], v[(k + 1) % m]));
                v.remove(k);
            }
            // An outline that crosses itself has no ear left: fan what remains.
            None => {
                out.extend((1..m - 1).map(|k| tri(v[0], v[k], v[k + 1])));
                return out;
            }
        }
    }
    out.push(tri(v[0], v[1], v[2]));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covered(tris: &[Tri]) -> f32 {
        tris.iter().map(|(t, _)| (cross(t[0], t[1], t[2]) * 0.5).abs()).sum()
    }

    #[test]
    fn a_concave_outline_is_covered_once_with_its_outline_edges_marked() {
        // An L shape: area 3.
        let l = [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0), (1.0, 2.0), (0.0, 2.0)];
        let tris = triangulate(&l);
        assert_eq!(tris.len(), 4);
        assert!((covered(&tris) - 3.0).abs() < 1e-4);
        let outline_edges: u32 = tris.iter().map(|(_, m)| m.count_ones()).sum();
        assert_eq!(outline_edges, 6);
    }

    #[test]
    fn a_quad_face_is_two_triangles_and_a_blob_is_a_fan() {
        assert_eq!(triangulate(&[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)]).len(), 2);
        let blob: Vec<Pt> = (0..200)
            .map(|i| {
                let t = i as f32 / 200.0 * std::f32::consts::TAU;
                let r = 50.0 + 8.0 * (5.0 * t).sin();
                (r * t.cos(), r * t.sin())
            })
            .collect();
        let tris = triangulate(&blob);
        assert!(tris.len() > 150 && tris.iter().all(|(_, m)| *m == 0b010));
        assert!((covered(&tris) - signed_area(&blob).abs()).abs() < 1.0);
    }

    #[test]
    fn clipping_keeps_the_part_inside_the_canvas() {
        let c = LayoutBox { x: 0.0, y: 0.0, width: 10.0, height: 10.0 };
        let clipped = clip_polygon(&[(-5.0, -5.0), (5.0, -5.0), (5.0, 5.0), (-5.0, 5.0)], c);
        assert!((signed_area(&clipped).abs() - 25.0).abs() < 1e-4);
        assert!(clip_polygon(&[(20.0, 20.0), (30.0, 20.0), (30.0, 30.0)], c).is_empty());
    }
}
