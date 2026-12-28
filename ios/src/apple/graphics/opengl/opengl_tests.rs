//! Unit tests for OpenGL ES extension aliasing, program-binary reporting, and merged ASTC lists.
//!
//! Run with the `ios` crate's unit test suite via `super::opengl_tests`. Uses `super::{constants,
//! extensions, framebuffers, merged_textures, register}` and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: extension-alias dispatch test, zero-program-binary query test, and merged
//! ASTC manifest and FNV-1a key test.

use super::constants::{PROGRAM_BINARY_FORMATS, PROGRAM_BINARY_FORMAT_COUNT};
use super::extensions::{get_integerv, SAME_AS_STANDARD};
use super::framebuffers::{bind_framebuffer, glGenRenderbuffers, renderbuffer_storage};
use super::merged_textures::{astc, picture_key, read_merged_list};
use super::register;
use super::shaders::move_global_initializers;
use crate::loader::symbols::Registry;

#[own_test]
fn extension_names_reach_this_layers_own_version_of_their_function() {
    // glBindFramebufferOES must bind the drawable's framebuffer as
    // glBindFramebuffer does here, not go straight to the system's.
    let mut registry = Registry::default();
    register(&mut registry);
    let function = |name: &str| registry.get(name).map(|(address, _)| address);
    assert_eq!(function("glBindFramebufferOES"), Some(bind_framebuffer as usize));
    assert_eq!(
        function("glRenderbufferStorageOES"),
        Some(renderbuffer_storage as usize)
    );
    assert_eq!(
        function("glGenRenderbuffersOES"),
        Some(glGenRenderbuffers as usize),
        "picks ES 1's name in ES 1 contexts"
    );
    for (extension, standard) in SAME_AS_STANDARD {
        if function(standard).is_some() {
            assert_eq!(function(extension), function(standard), "{extension}");
        }
    }
}

#[own_test]
fn no_saved_shader_programs_like_the_iphone() {
    // Unity turns on a shader cache when there are formats; its file names
    // aren't unique, so shaders got each other's programs.
    let mut count = 5;
    get_integerv(PROGRAM_BINARY_FORMAT_COUNT, &mut count);
    assert_eq!(count, 0);
    let mut formats = [7; 2];
    get_integerv(PROGRAM_BINARY_FORMATS, formats.as_mut_ptr());
    assert_eq!(formats, [7, 7], "no formats are written");
}

#[own_test]
fn merged_list_and_astc_sizes() {
    let list = read_merged_list(
        "# comment\n\
         2048 2048 1048576 00ff00ff00ff00ff 8 8\n\
         4 4 32 0000000000000001 6 6\n\
         bad line\n\
         8 8 32 0000000000000002 7 7\n\
         16 16 64 0000000000000003 8 8\n\
         16 16 64 0000000000000003 6 6\n",
    );
    // The bad line, the unknown block and the level listed twice with different blocks are left out.
    assert_eq!(list.len(), 2);
    assert_eq!(list[&(2048, 2048, 1048576, 0x00ff00ff00ff00ff)], (8, 8));
    assert_eq!(astc(2048, 2048, (8, 8)), (1048576, 0x93B7));
    assert_eq!(astc(2048, 2048, (6, 6)), (342 * 342 * 16, 0x93B4));
    assert_eq!(astc(1, 1, (12, 12)), (16, 0x93BD));
    assert_eq!(picture_key(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(picture_key(b"a"), 0xaf63_dc4c_8601_ec8c);
}

#[own_test]
fn conditional_global_initializers_stay_guarded_in_main() {
    let source = "\
#if NEED_VERTEX_COLOR
\t#if USE_FALLBACK
\t\tvec4 VertexColor = vec4(1, 1, 1, 1);
\t#else
\t\tattribute vec4 VertexColor;
\t#endif
#endif
/*
vec4 CommentedOut = vec4(0.0);
*/
void main()
{
\tgl_Position = vec4(0.0);
}
";
    let fixed = move_global_initializers(source);
    assert!(
        fixed.contains("vec4 VertexColor;\n#define GAMEBRIDGE_GLOBAL_INIT_0 1"),
        "{fixed}"
    );
    assert!(
        fixed.contains("{\n#ifdef GAMEBRIDGE_GLOBAL_INIT_0\nVertexColor = vec4(1, 1, 1, 1);\n#endif\n"),
        "{fixed}"
    );
    assert!(fixed.contains("vec4 CommentedOut = vec4(0.0);"), "{fixed}");
    assert!(!fixed.contains("CommentedOut = vec4(0.0);\n#endif"), "{fixed}");
}

#[own_test]
fn global_initializers_move_into_main() {
    let source = "uniform float A;\nfloat B = A * 2.0;\nlowp vec2 C = vec2(A, 1.0), D;\nvoid main()\n{\n gl_FragColor = vec4(B);\n}\n";
    let fixed = super::shaders::move_global_initializers(source);
    assert!(fixed.contains("float B;"), "{fixed}");
    assert!(fixed.contains("{\nB = A * 2.0;\n"), "{fixed}");
    assert!(fixed.contains("lowp vec2 C = vec2(A, 1.0), D;"), "{fixed}");
}
