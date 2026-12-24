//! Procedural 3D triangle mesh generators for built-in `SceneKit` primitive geometries.
//!
//! Used by `super::primitives` to synthesize vertex positions, smooth/flat normals, texture
//! coordinates, and triangle element indices for `SCNBox`, `SCNSphere`, `SCNPlane`,
//! `SCNCylinder`, `SCNCone`, `SCNCapsule`, `SCNTorus`, `SCNPyramid`, `SCNFloor`, and `SCNTube`.
//!
//! Uses `super::geometry::DecodedMesh` and `super::math`.
//!
//! Main parts, in order: segment and extent constants, public mesh builder functions, and shared
//! quad emission helper.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use super::geometry::DecodedMesh;
use super::math::{vector3_cross, vector3_normalize, vector3_sub, ScnVector3};

pub const DEFAULT_SPHERE_SEGMENTS: isize = 24;
pub const DEFAULT_RADIAL_SEGMENTS: isize = 24;
const DEFAULT_TORUS_RING_SEGMENTS: usize = 24;
const DEFAULT_TORUS_PIPE_SEGMENTS: usize = 16;
const FLOOR_HALF_EXTENT: f32 = 500.0;

/// Builds a 6-element box mesh matching SceneKit's face order (front, right, back, left, top, bottom).
pub fn build_box_mesh(width: f32, height: f32, length: f32) -> DecodedMesh {
    let (half_x, half_y, half_z) = (width.max(0.001) * 0.5, height.max(0.001) * 0.5, length.max(0.001) * 0.5);
    let mut mesh = DecodedMesh::default();
    let faces = [
        (
            [
                ScnVector3 {
                    x: -half_x,
                    y: -half_y,
                    z: half_z,
                },
                ScnVector3 {
                    x: half_x,
                    y: -half_y,
                    z: half_z,
                },
                ScnVector3 {
                    x: half_x,
                    y: half_y,
                    z: half_z,
                },
                ScnVector3 {
                    x: -half_x,
                    y: half_y,
                    z: half_z,
                },
            ],
            ScnVector3 { x: 0.0, y: 0.0, z: 1.0 },
        ),
        (
            [
                ScnVector3 {
                    x: half_x,
                    y: -half_y,
                    z: half_z,
                },
                ScnVector3 {
                    x: half_x,
                    y: -half_y,
                    z: -half_z,
                },
                ScnVector3 {
                    x: half_x,
                    y: half_y,
                    z: -half_z,
                },
                ScnVector3 {
                    x: half_x,
                    y: half_y,
                    z: half_z,
                },
            ],
            ScnVector3 { x: 1.0, y: 0.0, z: 0.0 },
        ),
        (
            [
                ScnVector3 {
                    x: half_x,
                    y: -half_y,
                    z: -half_z,
                },
                ScnVector3 {
                    x: -half_x,
                    y: -half_y,
                    z: -half_z,
                },
                ScnVector3 {
                    x: -half_x,
                    y: half_y,
                    z: -half_z,
                },
                ScnVector3 {
                    x: half_x,
                    y: half_y,
                    z: -half_z,
                },
            ],
            ScnVector3 {
                x: 0.0,
                y: 0.0,
                z: -1.0,
            },
        ),
        (
            [
                ScnVector3 {
                    x: -half_x,
                    y: -half_y,
                    z: -half_z,
                },
                ScnVector3 {
                    x: -half_x,
                    y: -half_y,
                    z: half_z,
                },
                ScnVector3 {
                    x: -half_x,
                    y: half_y,
                    z: half_z,
                },
                ScnVector3 {
                    x: -half_x,
                    y: half_y,
                    z: -half_z,
                },
            ],
            ScnVector3 {
                x: -1.0,
                y: 0.0,
                z: 0.0,
            },
        ),
        (
            [
                ScnVector3 {
                    x: -half_x,
                    y: half_y,
                    z: half_z,
                },
                ScnVector3 {
                    x: half_x,
                    y: half_y,
                    z: half_z,
                },
                ScnVector3 {
                    x: half_x,
                    y: half_y,
                    z: -half_z,
                },
                ScnVector3 {
                    x: -half_x,
                    y: half_y,
                    z: -half_z,
                },
            ],
            ScnVector3 { x: 0.0, y: 1.0, z: 0.0 },
        ),
        (
            [
                ScnVector3 {
                    x: -half_x,
                    y: -half_y,
                    z: -half_z,
                },
                ScnVector3 {
                    x: half_x,
                    y: -half_y,
                    z: -half_z,
                },
                ScnVector3 {
                    x: half_x,
                    y: -half_y,
                    z: half_z,
                },
                ScnVector3 {
                    x: -half_x,
                    y: -half_y,
                    z: half_z,
                },
            ],
            ScnVector3 {
                x: 0.0,
                y: -1.0,
                z: 0.0,
            },
        ),
    ];
    for (corners, normal) in faces {
        let mut triangles = Vec::with_capacity(2);
        push_quad(&mut mesh, &mut triangles, corners, normal);
        mesh.element_triangles.push(triangles);
    }
    mesh
}

/// Builds a UV sphere mesh with `radius` and `segments` radial divisions.
pub fn build_sphere_mesh(radius: f32, segments: usize) -> DecodedMesh {
    let safe_radius = radius.max(0.001);
    let slices = segments.clamp(6, 64);
    let stacks = (slices / 2).max(4);
    let mut mesh = DecodedMesh::default();
    let mut triangles = Vec::new();
    for stack in 0..=stacks {
        let vertical = stack as f32 / stacks as f32;
        let (sin_phi, cos_phi) = (vertical * PI).sin_cos();
        for slice in 0..=slices {
            let horizontal = slice as f32 / slices as f32;
            let (sin_theta, cos_theta) = (horizontal * TAU).sin_cos();
            let normal = ScnVector3 {
                x: sin_phi * cos_theta,
                y: cos_phi,
                z: sin_phi * sin_theta,
            };
            mesh.positions.push(ScnVector3 {
                x: normal.x * safe_radius,
                y: normal.y * safe_radius,
                z: normal.z * safe_radius,
            });
            mesh.normals.push(normal);
            mesh.texcoords.push([1.0 - horizontal, vertical]);
        }
    }
    let row_stride = slices + 1;
    for stack in 0..stacks {
        for slice in 0..slices {
            let top_left = stack * row_stride + slice;
            let bottom_left = (stack + 1) * row_stride + slice;
            triangles.push([top_left, top_left + 1, bottom_left]);
            triangles.push([top_left + 1, bottom_left + 1, bottom_left]);
        }
    }
    mesh.element_triangles.push(triangles);
    mesh
}

/// Builds a single XY plane mesh facing `+Z`.
pub fn build_plane_mesh(width: f32, height: f32) -> DecodedMesh {
    let (half_x, half_y) = (width.max(0.001) * 0.5, height.max(0.001) * 0.5);
    let mut mesh = DecodedMesh::default();
    let mut triangles = Vec::new();
    push_quad(
        &mut mesh,
        &mut triangles,
        [
            ScnVector3 {
                x: -half_x,
                y: -half_y,
                z: 0.0,
            },
            ScnVector3 {
                x: half_x,
                y: -half_y,
                z: 0.0,
            },
            ScnVector3 {
                x: half_x,
                y: half_y,
                z: 0.0,
            },
            ScnVector3 {
                x: -half_x,
                y: half_y,
                z: 0.0,
            },
        ],
        ScnVector3 { x: 0.0, y: 0.0, z: 1.0 },
    );
    mesh.element_triangles.push(triangles);
    mesh
}

/// Builds a capped cylinder or cone frustum mesh centered along the Y axis.
pub fn build_frustum_mesh(top_radius: f32, bottom_radius: f32, height: f32, segments: usize) -> DecodedMesh {
    let slices = segments.clamp(6, 64);
    let half_y = height.max(0.001) * 0.5;
    let clamped_top = top_radius.max(0.0);
    let clamped_bottom = bottom_radius.max(0.0);
    let slope_y = (clamped_bottom - clamped_top) / height.max(0.001);
    let mut mesh = DecodedMesh::default();
    let mut side_triangles = Vec::new();
    for slice in 0..=slices {
        let fraction = slice as f32 / slices as f32;
        let (sine, cosine) = (fraction * TAU).sin_cos();
        let normal = vector3_normalize(ScnVector3 {
            x: cosine,
            y: slope_y,
            z: sine,
        });
        mesh.positions.push(ScnVector3 {
            x: cosine * clamped_top,
            y: half_y,
            z: sine * clamped_top,
        });
        mesh.normals.push(normal);
        mesh.texcoords.push([fraction, 0.0]);
        mesh.positions.push(ScnVector3 {
            x: cosine * clamped_bottom,
            y: -half_y,
            z: sine * clamped_bottom,
        });
        mesh.normals.push(normal);
        mesh.texcoords.push([fraction, 1.0]);
    }
    for slice in 0..slices {
        let base = slice * 2;
        side_triangles.push([base, base + 2, base + 1]);
        side_triangles.push([base + 2, base + 3, base + 1]);
    }
    mesh.element_triangles.push(side_triangles);
    if clamped_top > 0.0001 {
        push_disk_cap(&mut mesh, clamped_top, half_y, 1.0, slices);
    }
    if clamped_bottom > 0.0001 {
        push_disk_cap(&mut mesh, clamped_bottom, -half_y, -1.0, slices);
    }
    mesh
}

/// Builds a vertical capsule mesh with hemispherical caps of radius `cap_radius`.
pub fn build_capsule_mesh(cap_radius: f32, height: f32) -> DecodedMesh {
    let radius = cap_radius.max(0.001);
    let cylinder_half = ((height - 2.0 * radius) * 0.5).max(0.0);
    let slices = DEFAULT_RADIAL_SEGMENTS as usize;
    let hemi_stacks = 6usize;
    let total_rings = hemi_stacks * 2 + 1;
    let mut mesh = DecodedMesh::default();
    let mut triangles = Vec::new();
    for ring in 0..=total_rings {
        let (ring_y, ring_radius, normal_y, normal_radial) = if ring <= hemi_stacks {
            let (sine, cosine) = (FRAC_PI_2 * (1.0 - ring as f32 / hemi_stacks as f32)).sin_cos();
            (cylinder_half + radius * sine, radius * cosine, sine, cosine)
        } else {
            let bottom_step = ring - hemi_stacks - 1;
            let (sine, cosine) = (-FRAC_PI_2 * (bottom_step as f32 / hemi_stacks as f32)).sin_cos();
            (-cylinder_half + radius * sine, radius * cosine, sine, cosine)
        };
        let vertical = ring as f32 / total_rings as f32;
        for slice in 0..=slices {
            let horizontal = slice as f32 / slices as f32;
            let (sine, cosine) = (horizontal * TAU).sin_cos();
            mesh.positions.push(ScnVector3 {
                x: cosine * ring_radius,
                y: ring_y,
                z: sine * ring_radius,
            });
            mesh.normals.push(vector3_normalize(ScnVector3 {
                x: cosine * normal_radial,
                y: normal_y,
                z: sine * normal_radial,
            }));
            mesh.texcoords.push([1.0 - horizontal, vertical]);
        }
    }
    let row_stride = slices + 1;
    for ring in 0..total_rings {
        for slice in 0..slices {
            let top_left = ring * row_stride + slice;
            let bottom_left = (ring + 1) * row_stride + slice;
            triangles.push([top_left, top_left + 1, bottom_left]);
            triangles.push([top_left + 1, bottom_left + 1, bottom_left]);
        }
    }
    mesh.element_triangles.push(triangles);
    mesh
}

/// Builds a torus mesh lying in the XZ plane with `ring_radius` and `pipe_radius`.
pub fn build_torus_mesh(ring_radius: f32, pipe_radius: f32) -> DecodedMesh {
    let major = ring_radius.max(0.001);
    let minor = pipe_radius.max(0.001);
    let mut mesh = DecodedMesh::default();
    let mut triangles = Vec::new();
    for ring in 0..=DEFAULT_TORUS_RING_SEGMENTS {
        let ring_fraction = ring as f32 / DEFAULT_TORUS_RING_SEGMENTS as f32;
        let (sin_phi, cos_phi) = (ring_fraction * TAU).sin_cos();
        for pipe in 0..=DEFAULT_TORUS_PIPE_SEGMENTS {
            let pipe_fraction = pipe as f32 / DEFAULT_TORUS_PIPE_SEGMENTS as f32;
            let (sin_theta, cos_theta) = (pipe_fraction * TAU).sin_cos();
            let radial = major + minor * cos_theta;
            mesh.positions.push(ScnVector3 {
                x: radial * cos_phi,
                y: minor * sin_theta,
                z: radial * sin_phi,
            });
            mesh.normals.push(vector3_normalize(ScnVector3 {
                x: cos_theta * cos_phi,
                y: sin_theta,
                z: cos_theta * sin_phi,
            }));
            mesh.texcoords.push([ring_fraction, pipe_fraction]);
        }
    }
    let stride = DEFAULT_TORUS_PIPE_SEGMENTS + 1;
    for ring in 0..DEFAULT_TORUS_RING_SEGMENTS {
        for pipe in 0..DEFAULT_TORUS_PIPE_SEGMENTS {
            let first = ring * stride + pipe;
            let next = (ring + 1) * stride + pipe;
            triangles.push([first, first + 1, next]);
            triangles.push([next, first + 1, next + 1]);
        }
    }
    mesh.element_triangles.push(triangles);
    mesh
}

/// Builds a 4-sided pyramid with its base on `y = 0` and apex at `(0, height, 0)`.
pub fn build_pyramid_mesh(width: f32, height: f32, length: f32) -> DecodedMesh {
    let (half_x, half_z) = (width.max(0.001) * 0.5, length.max(0.001) * 0.5);
    let apex = ScnVector3 {
        x: 0.0,
        y: height.max(0.001),
        z: 0.0,
    };
    let base_corners = [
        ScnVector3 {
            x: -half_x,
            y: 0.0,
            z: half_z,
        },
        ScnVector3 {
            x: half_x,
            y: 0.0,
            z: half_z,
        },
        ScnVector3 {
            x: half_x,
            y: 0.0,
            z: -half_z,
        },
        ScnVector3 {
            x: -half_x,
            y: 0.0,
            z: -half_z,
        },
    ];
    let mut mesh = DecodedMesh::default();
    let mut triangles = Vec::new();
    for side in 0..4 {
        let first = base_corners[side];
        let second = base_corners[(side + 1) % 4];
        let normal = vector3_normalize(vector3_cross(vector3_sub(second, first), vector3_sub(apex, first)));
        let start = mesh.positions.len();
        mesh.positions.extend_from_slice(&[first, second, apex]);
        mesh.normals.extend_from_slice(&[normal; 3]);
        mesh.texcoords.extend_from_slice(&[[0.0, 1.0], [1.0, 1.0], [0.5, 0.0]]);
        triangles.push([start, start + 1, start + 2]);
    }
    push_quad(
        &mut mesh,
        &mut triangles,
        [base_corners[3], base_corners[2], base_corners[1], base_corners[0]],
        ScnVector3 {
            x: 0.0,
            y: -1.0,
            z: 0.0,
        },
    );
    mesh.element_triangles.push(triangles);
    mesh
}

/// Builds a large horizontal ground plane on `y = 0` facing `+Y`.
pub fn build_floor_mesh() -> DecodedMesh {
    let mut mesh = DecodedMesh::default();
    let mut triangles = Vec::new();
    push_quad(
        &mut mesh,
        &mut triangles,
        [
            ScnVector3 {
                x: -FLOOR_HALF_EXTENT,
                y: 0.0,
                z: FLOOR_HALF_EXTENT,
            },
            ScnVector3 {
                x: FLOOR_HALF_EXTENT,
                y: 0.0,
                z: FLOOR_HALF_EXTENT,
            },
            ScnVector3 {
                x: FLOOR_HALF_EXTENT,
                y: 0.0,
                z: -FLOOR_HALF_EXTENT,
            },
            ScnVector3 {
                x: -FLOOR_HALF_EXTENT,
                y: 0.0,
                z: -FLOOR_HALF_EXTENT,
            },
        ],
        ScnVector3 { x: 0.0, y: 1.0, z: 0.0 },
    );
    mesh.element_triangles.push(triangles);
    mesh
}

/// Builds a hollow cylindrical tube mesh with outer and inner walls.
pub fn build_tube_mesh(inner_radius: f32, outer_radius: f32, height: f32) -> DecodedMesh {
    let outer = outer_radius.max(0.002);
    let inner = inner_radius.clamp(0.001, outer - 0.0005);
    let half_y = height.max(0.001) * 0.5;
    let slices = DEFAULT_RADIAL_SEGMENTS as usize;
    let mut mesh = DecodedMesh::default();
    let mut triangles = Vec::new();
    for (radius, flip) in [(outer, false), (inner, true)] {
        let base = mesh.positions.len();
        for slice in 0..=slices {
            let fraction = slice as f32 / slices as f32;
            let (sine, cosine) = (fraction * TAU).sin_cos();
            let sign = if flip { -1.0 } else { 1.0 };
            let normal = ScnVector3 {
                x: cosine * sign,
                y: 0.0,
                z: sine * sign,
            };
            mesh.positions.push(ScnVector3 {
                x: cosine * radius,
                y: half_y,
                z: sine * radius,
            });
            mesh.normals.push(normal);
            mesh.texcoords.push([fraction, 0.0]);
            mesh.positions.push(ScnVector3 {
                x: cosine * radius,
                y: -half_y,
                z: sine * radius,
            });
            mesh.normals.push(normal);
            mesh.texcoords.push([fraction, 1.0]);
        }
        for slice in 0..slices {
            let ring = base + slice * 2;
            if flip {
                triangles.push([ring, ring + 1, ring + 2]);
                triangles.push([ring + 2, ring + 1, ring + 3]);
            } else {
                triangles.push([ring, ring + 2, ring + 1]);
                triangles.push([ring + 2, ring + 3, ring + 1]);
            }
        }
    }
    push_ring_cap(&mut mesh, &mut triangles, [inner, outer], half_y, 1.0, slices);
    push_ring_cap(&mut mesh, &mut triangles, [inner, outer], -half_y, -1.0, slices);
    mesh.element_triangles.push(triangles);
    mesh
}

/// Closes one end of a tube: a flat ring between the inner and outer radius.
fn push_ring_cap(
    mesh: &mut DecodedMesh,
    triangles: &mut Vec<[usize; 3]>,
    radii: [f32; 2],
    plane_y: f32,
    normal_y: f32,
    slices: usize,
) {
    let base = mesh.positions.len();
    for slice in 0..=slices {
        let fraction = slice as f32 / slices as f32;
        let (sine, cosine) = (fraction * TAU).sin_cos();
        for (rim, radius) in radii.into_iter().enumerate() {
            mesh.positions.push(ScnVector3 {
                x: cosine * radius,
                y: plane_y,
                z: sine * radius,
            });
            mesh.normals.push(ScnVector3 {
                x: 0.0,
                y: normal_y,
                z: 0.0,
            });
            mesh.texcoords.push([fraction, rim as f32]);
        }
    }
    for slice in 0..slices {
        let inner = base + slice * 2;
        let (outer, next_inner, next_outer) = (inner + 1, inner + 2, inner + 3);
        if normal_y > 0.0 {
            triangles.push([inner, next_outer, outer]);
            triangles.push([inner, next_inner, next_outer]);
        } else {
            triangles.push([inner, outer, next_outer]);
            triangles.push([inner, next_outer, next_inner]);
        }
    }
}

fn push_quad(mesh: &mut DecodedMesh, triangles: &mut Vec<[usize; 3]>, corners: [ScnVector3; 4], normal: ScnVector3) {
    let base = mesh.positions.len();
    mesh.positions.extend_from_slice(&corners);
    mesh.normals.extend_from_slice(&[normal; 4]);
    mesh.texcoords
        .extend_from_slice(&[[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]);
    triangles.push([base, base + 1, base + 2]);
    triangles.push([base, base + 2, base + 3]);
}

fn push_disk_cap(mesh: &mut DecodedMesh, radius: f32, plane_y: f32, normal_y: f32, slices: usize) {
    let mut cap = Vec::new();
    let center = mesh.positions.len();
    let normal = ScnVector3 {
        x: 0.0,
        y: normal_y,
        z: 0.0,
    };
    mesh.positions.push(ScnVector3 {
        x: 0.0,
        y: plane_y,
        z: 0.0,
    });
    mesh.normals.push(normal);
    mesh.texcoords.push([0.5, 0.5]);
    for slice in 0..=slices {
        let (sine, cosine) = ((slice as f32 / slices as f32) * TAU).sin_cos();
        mesh.positions.push(ScnVector3 {
            x: cosine * radius,
            y: plane_y,
            z: sine * radius,
        });
        mesh.normals.push(normal);
        mesh.texcoords.push([0.5 + 0.5 * cosine, 0.5 + 0.5 * normal_y * sine]);
    }
    for slice in 0..slices {
        if normal_y > 0.0 {
            cap.push([center, center + 1 + slice + 1, center + 1 + slice]);
        } else {
            cap.push([center, center + 1 + slice, center + 1 + slice + 1]);
        }
    }
    mesh.element_triangles.push(cap);
}
