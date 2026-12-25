//! A mesh that never moves, as triangles that are quick to find.
//!
//! Used by `super::{shapes, touches, rays}`.
//!
//! The triangles sit in a tree of boxes. Each edge knows whether something can bump against it: an edge in the middle
//! of a flat floor must not stop what slides over it.
//!
//! Main parts, in order: `Triangles`, how it is made, and finding the triangles near something.

use std::collections::HashMap;

use super::vectors::{Extent, Vector};

/// Triangles in a last branch of the tree.
const FEW: usize = 4;
/// Two triangles that bend less than this (as a cosine, about 10 degrees) are one floor.
const FLAT: f64 = 0.985;

#[derive(Clone, Debug)]
pub(super) struct Triangle {
    pub(super) corners: [Vector; 3],
    pub(super) normal: Vector,
    /// Whether the edge after each corner can be bumped against.
    pub(super) bumps: [bool; 3],
}

#[derive(Clone, Debug)]
struct Branch {
    extent: Extent,
    /// The triangles from here up to there; in a branch with others below, the place of the second of those instead.
    from: usize,
    to: usize,
    second: Option<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct Triangles {
    triangles: Vec<Triangle>,
    branches: Vec<Branch>,
}

impl Triangles {
    pub(crate) fn new(corners: impl IntoIterator<Item = [Vector; 3]>) -> Triangles {
        let mut triangles: Vec<Triangle> = corners
            .into_iter()
            .filter(|corners| corners.iter().all(|corner| corner.is_finite()))
            .filter_map(|corners| {
                let normal = (corners[1] - corners[0]).cross(corners[2] - corners[0]).unit()?;
                Some(Triangle {
                    corners,
                    normal,
                    bumps: [true; 3],
                })
            })
            .collect();
        smooth_floors(&mut triangles);
        let mut made = Triangles {
            branches: Vec::new(),
            triangles,
        };
        made.grow(0, made.triangles.len());
        made
    }

    pub(crate) fn extent(&self) -> Extent {
        self.branches.first().map_or(Extent::NOTHING, |branch| branch.extent)
    }

    /// The same mesh, larger or smaller along each axis.
    pub(super) fn scaled(&self, by: Vector) -> Triangles {
        // Turned the other way round when mirrored, so that its front stays the front.
        let mirrored = by.x * by.y * by.z < 0.0;
        Triangles::new(self.triangles.iter().map(|triangle| {
            let [a, b, c] = triangle.corners.map(|corner| corner.by_parts(by));
            if mirrored {
                [a, c, b]
            } else {
                [a, b, c]
            }
        }))
    }

    pub(crate) fn corners(&self) -> Vec<Vector> {
        self.triangles.iter().flat_map(|triangle| triangle.corners).collect()
    }

    fn grow(&mut self, from: usize, to: usize) {
        let extent = Extent::around(self.triangles[from..to].iter().flat_map(|triangle| triangle.corners));
        let here = self.branches.len();
        self.branches.push(Branch {
            extent,
            from,
            to,
            second: None,
        });
        if to - from <= FEW {
            return;
        }
        let size = extent.size();
        let along = |triangle: &Triangle| {
            let sum = triangle.corners[0] + triangle.corners[1] + triangle.corners[2];
            if size.x >= size.y && size.x >= size.z {
                sum.x
            } else if size.y >= size.z {
                sum.y
            } else {
                sum.z
            }
        };
        let half = (to - from) / 2;
        self.triangles[from..to].select_nth_unstable_by(half, |one, other| along(one).total_cmp(&along(other)));
        self.grow(from, from + half);
        self.branches[here].second = Some(self.branches.len());
        self.grow(from + half, to);
    }

    /// Calls `with` for every triangle in a branch whose box `may` want.
    pub(super) fn each(&self, may: &dyn Fn(&Extent) -> bool, with: &mut dyn FnMut(&Triangle)) {
        let mut open = vec![0];
        while let Some(here) = open.pop() {
            let Some(branch) = self.branches.get(here).filter(|branch| may(&branch.extent)) else {
                continue;
            };
            match branch.second {
                Some(second) => open.extend([second, here + 1]),
                None => self.triangles[branch.from..branch.to].iter().for_each(&mut *with),
            }
        }
    }
}

/// Finds the edges that two nearly flat triangles share; nothing can bump against those.
fn smooth_floors(triangles: &mut [Triangle]) {
    // Corners count as the same when they are, up to the last digits of a 32-bit number.
    let key = |corner: Vector| corner.parts().map(|part| (part as f32 + 0.0).to_bits());
    let mut sharers: HashMap<[[u32; 3]; 2], Vec<(usize, usize)>> = HashMap::new();
    for (place, triangle) in triangles.iter().enumerate() {
        for edge in 0..3 {
            let mut ends = [key(triangle.corners[edge]), key(triangle.corners[(edge + 1) % 3])];
            ends.sort_unstable();
            sharers.entry(ends).or_default().push((place, edge));
        }
    }
    for sharing in sharers.values() {
        if let [(one, one_edge), (other, other_edge)] = sharing[..] {
            // Both ways round count, since some meshes have their triangles turned anyhow.
            if triangles[one].normal.dot(triangles[other].normal).abs() > FLAT {
                triangles[one].bumps[one_edge] = false;
                triangles[other].bumps[other_edge] = false;
            }
        }
    }
}
