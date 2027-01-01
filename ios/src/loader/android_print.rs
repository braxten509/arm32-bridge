//! Joins Android's print screen and the game's `UIPrintInteractionController`.
//!
//! `register` is called by `super::android` when a game starts; the app's own calls arrive here straight from
//! Java. Uses `super::android` to call the activity and `screens::controls::printing`.
//!
//! Main parts, in order: `register`, what the app tells of its print screen, and what the game asks of it.

use jni_sys::*;

use super::android::{call_activity_on, current_java_activity};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::printing::{
    lay_out, print_screen_closed, set_print_screen, PrintEnd, PrintScreen,
};

/// The paper's width and height, then its margins from the left, top, right and bottom.
const NUMBERS: usize = 6;

/// Lets games print through the app.
pub(super) fn register() {
    set_print_screen(PrintScreen {
        show: show_print,
        pages: print_pages,
        close: close_print,
    });
}

/// Asks for the job's pages on a paper, in points.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosPrinting_nativeLayOut(
    environment: *mut JNIEnv,
    _printing: jobject,
    number: jlong,
    layout: jlong,
    sizes: jfloatArray,
) {
    let mut found = [0f32; NUMBERS];
    ((**environment).GetFloatArrayRegion.unwrap())(environment, sizes, 0, NUMBERS as jsize, found.as_mut_ptr());
    let [width, height, left, top, right, bottom] = found.map(f64::from);
    let printable = Rect::new(left, top, width - left - right, height - top - bottom);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        lay_out(
            number as u64,
            layout as u64,
            Rect::new(0.0, 0.0, width, height),
            printable,
        );
    })));
}

/// The print screen is closed: 0 printed, 1 given up by the person, 2 failed.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosPrinting_nativeEnded(
    _environment: *mut JNIEnv,
    _printing: jobject,
    number: jlong,
    how: jint,
) {
    let end = match how {
        0 => PrintEnd::Printed,
        1 => PrintEnd::Cancelled,
        _ => PrintEnd::Failed,
    };
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        print_screen_closed(number as u64, end);
    })));
}

/// The steps the app knows: show the screen, take the pages, close.
const SHOW: jint = 0;
const PAGES: jint = 1;
const CLOSE: jint = 2;

fn step(step: jint, number: u64, layout: u64, text: &str, value: jint) -> bool {
    unsafe {
        let Some(java) = current_java_activity() else {
            return false;
        };
        let Ok(text) = std::ffi::CString::new(text) else {
            return false;
        };
        let environment = java.environment;
        let functions = &**environment;
        let string = (functions.NewStringUTF.unwrap())(environment, text.as_ptr());
        let arguments = [
            jvalue { i: step },
            jvalue { j: number as jlong },
            jvalue { j: layout as jlong },
            jvalue { l: string },
            jvalue { i: value },
        ];
        let is_called = call_activity_on(&java, c"print", c"(IJJLjava/lang/String;I)V", &arguments);
        (functions.DeleteLocalRef.unwrap())(environment, string);
        is_called
    }
}

fn show_print(number: u64, name: &str, on_its_side: bool) -> bool {
    step(SHOW, number, 0, name, on_its_side.into())
}

fn print_pages(number: u64, layout: u64, path: &str, count: usize) {
    step(PAGES, number, layout, path, count as jint);
}

fn close_print(number: u64) {
    step(CLOSE, number, 0, "", 0);
}
