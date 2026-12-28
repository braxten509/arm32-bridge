//! Checks that a built-in's name is swapped without touching a shader's own name that holds it.
//!
//! Tests `glsl_words`, on text written for this file.
//!
//! Main parts: the one check of such a swap.

use super::replace_names;

#[own_test]
fn own_names_survive_swapping_built_in_names() {
    let kernel = "uvec3 m_gl_GlobalInvocationID = gl_GlobalInvocationID.xyz;";
    let swapped = replace_names(kernel, &[("gl_GlobalInvocationID", "(first + gl_GlobalInvocationID)")]);
    assert_eq!(
        swapped,
        "uvec3 m_gl_GlobalInvocationID = (first + gl_GlobalInvocationID).xyz;"
    );
}
