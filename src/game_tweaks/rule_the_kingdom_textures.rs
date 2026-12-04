//! Hooks Rule the Kingdom's image loader so 2x texture packs know each loaded image path.
//!
//! Registered via `crate::game_tweaks::wraps` for `Render::GetImageData`. Uses
//! `crate::engine::{log, runtime}`, `super::texture_pack`, and `super::wraps`.
//!
//! Main parts, in order: `GET_IMAGE_DATA` symbol constant and the `get_image_data` wrap handler.

use crate::engine::runtime::{mem, ArgSource, Args, Ret, Uc};

/// `Render::GetImageData(char const* path, unsigned& w, unsigned& h, unsigned& bpp, void*)` (libkingdom.so 5.11).
pub const GET_IMAGE_DATA: &str = "_ZN6Render12GetImageDataEPKcRjS2_S2_Pv";

/// Runs the original image loader, then informs `texture_pack` which path was loaded.
pub fn get_image_data(uc: &mut Uc, args: &mut Args) -> Ret {
    // The fifth argument is on the stack; call_guest puts it back there.
    let arguments = [args.u32(), args.u32(), args.u32(), args.u32(), args.u32()];
    let pixels = match crate::engine::runtime::call_guest(uc, super::wraps::original(GET_IMAGE_DATA), &arguments) {
        Ok(result) => result as u32,
        Err(why) => {
            crate::engine::log::line(&format!("[textures] {GET_IMAGE_DATA}: {why}"));
            return Ret::U32(0);
        }
    };
    let [path, width, height, bits, _] = arguments;
    if pixels != 0 && path != 0 && super::texture_pack::active() {
        let memory = mem();
        let name = memory.string(path);
        super::texture_pack::loaded(
            &name,
            pixels,
            memory.read_u32(width),
            memory.read_u32(height),
            memory.read_u32(bits),
        );
    }
    Ret::U32(pixels)
}
