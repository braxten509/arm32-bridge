//! K-means color clustering and indexed palette mapping filters for Core Image.
//!
//! Used by `super::filter_list::build`. Uses `super::{effect, filter_list, raster, recipe}`
//! and `graphics::geometry`.
//!
//! Main parts, in order: `build_palette_or_kmeans`, `KMeans`, `PaletteIndex` (3D tree with
//! exact 16x16x16 cell cache), and `PaletteFilter` (`CIPalettize` and `CIPaletteCentroid`).

use std::sync::Arc;

use super::effect::{painted, Effect};
use super::filter_list::Inputs;
use super::raster::{Area, Raster};
use super::recipe::{covering, intersection, is_empty, is_endless, Recipe};
use crate::apple::graphics::geometry::Rect;

const MAX_KMEANS_COUNT: usize = 128;
const MAX_KMEANS_PASSES: usize = 20;
const PALETTE_GRID_SIDE: usize = 16;
const PALETTE_CELL_UNKNOWN: u32 = u32::MAX;

fn made(effect: impl Effect + 'static) -> Option<Arc<Recipe>> {
    Some(Arc::new(Recipe::Made(Box::new(effect))))
}

fn null_rect() -> Rect {
    Rect::new(f64::INFINITY, f64::INFINITY, 0.0, 0.0)
}

fn extent_of(inputs: &dyn Inputs) -> Rect {
    let values = inputs.vector("inputExtent");
    let read = |index: usize| values.get(index).copied().unwrap_or(0.0);
    Rect::new(read(0), read(1), read(2), read(3))
}

fn clamped_number(value: f64, low: f64, high: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

/// Builds `CIKMeans`, `CIPalettize`, and `CIPaletteCentroid` filters.
pub(super) fn build_palette_or_kmeans(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    let input = inputs.image("inputImage")?;
    match name {
        "CIKMeans" => made(KMeans {
            input,
            part: extent_of(inputs),
            means: inputs.image("inputMeans"),
            count: clamped_number(inputs.number("inputCount"), 1.0, MAX_KMEANS_COUNT as f64, 8.0).round() as usize,
            passes: clamped_number(inputs.number("inputPasses"), 0.0, MAX_KMEANS_PASSES as f64, 5.0).round() as usize,
        }),
        "CIPalettize" => made(PaletteFilter {
            input,
            palette: inputs.image("inputPaletteImage")?,
            centroid_only: false,
        }),
        "CIPaletteCentroid" => made(PaletteFilter {
            input,
            palette: inputs.image("inputPaletteImage")?,
            centroid_only: true,
        }),
        _ => None,
    }
}

struct KMeans {
    input: Arc<Recipe>,
    part: Rect,
    means: Option<Arc<Recipe>>,
    count: usize,
    passes: usize,
}

impl KMeans {
    fn sample_region(&self) -> Area {
        let whole = self.input.extent();
        if is_empty(whole) || is_endless(whole) {
            return Area::EMPTY;
        }
        let target = if is_empty(self.part) {
            whole
        } else {
            intersection(self.part, whole)
        };
        covering(target)
    }
}

impl Effect for KMeans {
    fn extent(&self) -> Rect {
        if let Some(means) = &self.means {
            let whole = means.extent();
            if is_empty(whole) || is_endless(whole) || whole.size.height != 1.0 {
                return null_rect();
            }
            let width = (whole.size.width as usize).min(self.count).max(1);
            return Rect::new(0.0, 0.0, width as f64, 1.0);
        }
        let region = self.sample_region();
        if region.width == 0 || region.height == 0 {
            return null_rect();
        }
        Rect::new(0.0, 0.0, self.count.max(1) as f64, 1.0)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        if is_empty(extent) {
            return Raster::new(area);
        }
        let width = extent.size.width as usize;
        let region = self.sample_region();
        let source = if region.width > 0 && region.height > 0 {
            Some(self.input.render(region, linear)?)
        } else {
            None
        };
        let mut centers: Vec<[f32; 4]> = if let Some(means_recipe) = &self.means {
            let means_area = covering(means_recipe.extent());
            let means_raster = means_recipe.render(means_area, linear)?;
            (0..width)
                .map(|index| means_raster.get_clamped(means_area.x + index as i64, means_area.y))
                .collect()
        } else {
            let pixels = &source.as_ref()?.pixels;
            if pixels.is_empty() {
                return Raster::new(area);
            }
            let total = pixels.len();
            (0..width)
                .map(|index| {
                    let pick = ((index as u64 * total as u64 + total as u64 / 2) / width as u64) as usize;
                    pixels[pick.min(total - 1)]
                })
                .collect()
        };
        if let Some(source) = &source {
            if self.passes > 0 {
                for _ in 0..self.passes {
                    let mut sums = vec![[0.0f64; 4]; width];
                    let mut counts = vec![0u64; width];
                    for &pixel in &source.pixels {
                        let best = nearest_linear(&centers, pixel);
                        for channel in 0..4 {
                            sums[best][channel] += f64::from(pixel[channel]);
                        }
                        counts[best] += 1;
                    }
                    for index in 0..width {
                        if counts[index] > 0 {
                            let denominator = counts[index] as f64;
                            centers[index] = std::array::from_fn(|channel| (sums[index][channel] / denominator) as f32);
                        }
                    }
                }
            }
        }
        painted(area, extent, |x, _| {
            centers.get(x as usize).copied().unwrap_or([0.0; 4])
        })
    }
}

fn nearest_linear(palette: &[[f32; 4]], pixel: [f32; 4]) -> usize {
    let mut best_index = 0usize;
    let mut best_distance = f32::INFINITY;
    for (index, entry) in palette.iter().enumerate() {
        let distance = (entry[0] - pixel[0]).powi(2) + (entry[1] - pixel[1]).powi(2) + (entry[2] - pixel[2]).powi(2);
        if distance < best_distance {
            best_distance = distance;
            best_index = index;
        }
    }
    best_index
}

fn straight_rgb(pixel: [f32; 4]) -> [f32; 3] {
    let alpha = pixel[3];
    if alpha > 0.0 {
        [pixel[0] / alpha, pixel[1] / alpha, pixel[2] / alpha]
    } else {
        [0.0; 3]
    }
}

struct PaletteNode {
    color: [f32; 3],
    palette_index: usize,
    axis: u8,
    left: Option<usize>,
    right: Option<usize>,
}

/// Exact nearest-color lookup over a fixed RGB palette using a 3D tree plus a cell cache.
struct PaletteIndex {
    colors: Vec<[f32; 3]>,
    nodes: Vec<PaletteNode>,
    root: Option<usize>,
    cells: Vec<u32>,
}

impl PaletteIndex {
    fn build(colors: Vec<[f32; 3]>) -> PaletteIndex {
        let mut nodes = Vec::with_capacity(colors.len());
        let mut order: Vec<usize> = (0..colors.len()).collect();
        let root = build_tree_node(&colors, &mut order, 0, &mut nodes);
        let mut index = PaletteIndex {
            colors,
            nodes,
            root,
            cells: Vec::new(),
        };
        if index.colors.len() > 8 {
            let side = PALETTE_GRID_SIDE;
            let step = 1.0f32 / side as f32;
            let cell_diagonal = (3.0f32).sqrt() * step;
            let mut cells = vec![PALETTE_CELL_UNKNOWN; side * side * side];
            for blue in 0..side {
                let blue_center = (blue as f32 + 0.5) * step;
                for green in 0..side {
                    let green_center = (green as f32 + 0.5) * step;
                    for red in 0..side {
                        let query = [(red as f32 + 0.5) * step, green_center, blue_center];
                        let (best_index, best_squared, second_squared) = index.two_nearest_tree(query);
                        if second_squared.sqrt() - best_squared.sqrt() > cell_diagonal {
                            cells[(blue * side + green) * side + red] = best_index as u32;
                        }
                    }
                }
            }
            index.cells = cells;
        }
        index
    }

    fn nearest(&self, query: [f32; 3]) -> usize {
        if self.colors.len() <= 8 {
            let mut best_index = 0usize;
            let mut best_squared = f32::INFINITY;
            for (index, &entry) in self.colors.iter().enumerate() {
                let distance_squared = color_distance_squared(entry, query);
                if distance_squared < best_squared {
                    best_squared = distance_squared;
                    best_index = index;
                }
            }
            return best_index;
        }
        if !self.cells.is_empty()
            && (0.0..=1.0).contains(&query[0])
            && (0.0..=1.0).contains(&query[1])
            && (0.0..=1.0).contains(&query[2])
        {
            let side = PALETTE_GRID_SIDE;
            let red = ((query[0] * side as f32).floor() as usize).min(side - 1);
            let green = ((query[1] * side as f32).floor() as usize).min(side - 1);
            let blue = ((query[2] * side as f32).floor() as usize).min(side - 1);
            let cached = self.cells[(blue * side + green) * side + red];
            if cached != PALETTE_CELL_UNKNOWN {
                return cached as usize;
            }
        }
        let mut best = (0usize, f32::INFINITY);
        if let Some(root) = self.root {
            self.search_tree(root, query, &mut best);
        }
        best.0
    }

    fn search_tree(&self, node_index: usize, query: [f32; 3], best: &mut (usize, f32)) {
        let node = &self.nodes[node_index];
        let distance_squared = color_distance_squared(node.color, query);
        if distance_squared < best.1 || (distance_squared == best.1 && node.palette_index < best.0) {
            *best = (node.palette_index, distance_squared);
        }
        let axis = node.axis as usize;
        let delta = query[axis] - node.color[axis];
        let (near, far) = if delta <= 0.0 {
            (node.left, node.right)
        } else {
            (node.right, node.left)
        };
        if let Some(child) = near {
            self.search_tree(child, query, best);
        }
        if delta * delta <= best.1 {
            if let Some(child) = far {
                self.search_tree(child, query, best);
            }
        }
    }

    fn two_nearest_tree(&self, query: [f32; 3]) -> (usize, f32, f32) {
        let mut first = (0usize, f32::INFINITY);
        let mut second_squared = f32::INFINITY;
        if let Some(root) = self.root {
            self.search_two_tree(root, query, &mut first, &mut second_squared);
        }
        (first.0, first.1, second_squared)
    }

    fn search_two_tree(&self, node_index: usize, query: [f32; 3], first: &mut (usize, f32), second_squared: &mut f32) {
        let node = &self.nodes[node_index];
        let distance_squared = color_distance_squared(node.color, query);
        if distance_squared < first.1 || (distance_squared == first.1 && node.palette_index < first.0) {
            *second_squared = first.1;
            *first = (node.palette_index, distance_squared);
        } else if distance_squared < *second_squared {
            *second_squared = distance_squared;
        }
        let axis = node.axis as usize;
        let delta = query[axis] - node.color[axis];
        let (near, far) = if delta <= 0.0 {
            (node.left, node.right)
        } else {
            (node.right, node.left)
        };
        if let Some(child) = near {
            self.search_two_tree(child, query, first, second_squared);
        }
        if delta * delta <= *second_squared {
            if let Some(child) = far {
                self.search_two_tree(child, query, first, second_squared);
            }
        }
    }
}

fn color_distance_squared(first: [f32; 3], second: [f32; 3]) -> f32 {
    let red = first[0] - second[0];
    let green = first[1] - second[1];
    let blue = first[2] - second[2];
    red * red + green * green + blue * blue
}

fn build_tree_node(
    colors: &[[f32; 3]],
    slice: &mut [usize],
    depth: usize,
    nodes: &mut Vec<PaletteNode>,
) -> Option<usize> {
    if slice.is_empty() {
        return None;
    }
    let axis = depth % 3;
    let middle = slice.len() / 2;
    slice.select_nth_unstable_by(middle, |&left, &right| {
        colors[left][axis].total_cmp(&colors[right][axis])
    });
    let palette_index = slice[middle];
    let slot = nodes.len();
    nodes.push(PaletteNode {
        color: colors[palette_index],
        palette_index,
        axis: axis as u8,
        left: None,
        right: None,
    });
    let left = build_tree_node(colors, &mut slice[..middle], depth + 1, nodes);
    let right = build_tree_node(colors, &mut slice[middle + 1..], depth + 1, nodes);
    nodes[slot].left = left;
    nodes[slot].right = right;
    Some(slot)
}

struct PaletteFilter {
    input: Arc<Recipe>,
    palette: Arc<Recipe>,
    centroid_only: bool,
}

impl PaletteFilter {
    fn valid_palette_extent(&self) -> Option<Rect> {
        let whole = self.palette.extent();
        if is_empty(whole) || is_endless(whole) || whole.size.height != 1.0 {
            None
        } else {
            Some(whole)
        }
    }
}

impl Effect for PaletteFilter {
    fn extent(&self) -> Rect {
        let Some(palette_rect) = self.valid_palette_extent() else {
            return null_rect();
        };
        if self.centroid_only {
            Rect::new(0.0, 0.0, palette_rect.size.width, 1.0)
        } else {
            self.input.extent()
        }
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let Some(palette_rect) = self.valid_palette_extent() else {
            return Raster::new(area);
        };
        let palette_area = covering(palette_rect);
        let palette_raster = self.palette.render(palette_area, linear)?;
        let straight_palette: Vec<[f32; 3]> = (0..palette_area.width)
            .map(|index| straight_rgb(palette_raster.get(palette_area.x + index as i64, palette_area.y)))
            .collect();
        if straight_palette.is_empty() {
            return Raster::new(area);
        }
        let lookup = PaletteIndex::build(straight_palette);
        if !self.centroid_only {
            let source = self.input.render(area, linear)?;
            return painted(area, self.extent(), |x, y| {
                let pixel = source.get(x, y);
                let alpha = pixel[3];
                if alpha <= 0.0 {
                    return [0.0; 4];
                }
                let chosen = lookup.colors[lookup.nearest(straight_rgb(pixel))];
                [chosen[0] * alpha, chosen[1] * alpha, chosen[2] * alpha, alpha]
            });
        }
        let whole = self.input.extent();
        if is_empty(whole) || is_endless(whole) {
            return Raster::new(area);
        }
        let region = covering(whole);
        let source = self.input.render(region, linear)?;
        let mut sums = vec![[0.0f64; 2]; lookup.colors.len()];
        let mut counts = vec![0u64; lookup.colors.len()];
        for row in 0..region.height {
            for column in 0..region.width {
                let pixel = source.pixels[row * region.width + column];
                if pixel[3] <= 0.0 {
                    continue;
                }
                let chosen = lookup.nearest(straight_rgb(pixel));
                sums[chosen][0] += (region.x + column as i64) as f64 + 0.5;
                sums[chosen][1] += (region.y + row as i64) as f64 + 0.5;
                counts[chosen] += 1;
            }
        }
        painted(area, self.extent(), |x, _| {
            let index = x as usize;
            if let Some(&count) = counts.get(index) {
                if count > 0 {
                    return [
                        (sums[index][0] / count as f64) as f32,
                        (sums[index][1] / count as f64) as f32,
                        0.0,
                        1.0,
                    ];
                }
            }
            [0.0; 4]
        })
    }
}
