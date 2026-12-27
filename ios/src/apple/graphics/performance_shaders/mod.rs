//! Metal Performance Shaders: images, matrices, arrays, image and matrix kernels and the neural network.
//!
//! Every kernel reads its textures and buffers back and computes on the processor, in the order the
//! command buffer records, so it works on any graphics chip.
//!
//! Used by `apple::register`. Uses `graphics::metal`, the runtime and `apple::shared`.
//!
//! Main parts, in order: what all kernels share (kernel, picture, texels), the data (images, arrays,
//! many_dimensions, states), the image kernels, the matrix kernels and the network layers and graph.

mod arrays;
mod graph;
mod graph_nodes;
mod image_filters;
mod image_geometry;
mod image_histograms;
mod image_lines;
mod image_points;
mod image_statistics;
mod images;
mod kernel;
mod many_dimensions;
mod matrix_kernels;
mod matrix_solvers;
mod network_arithmetic;
mod network_kernels;
mod network_layers;
mod network_operations;
mod network_weights;
mod neurons;
mod picture;
mod states;
mod texels;

use crate::loader::symbols::Registry;

/// Makes the classes and functions; a class is made after the class it is a kind of.
pub fn register(registry: &mut Registry) {
    kernel::register();
    images::register(registry);
    arrays::register();
    many_dimensions::register();
    states::register(registry);
    image_filters::register();
    image_geometry::register();
    image_points::register();
    image_statistics::register();
    image_histograms::register();
    image_lines::register();
    matrix_kernels::register();
    matrix_solvers::register();
    network_kernels::register();
    network_layers::register();
    network_weights::register();
    network_arithmetic::register();
    network_operations::register();
    graph_nodes::register();
    graph::register();
}
