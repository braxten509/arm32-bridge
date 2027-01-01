//! What a page's script asks of the app: panels, messages, new windows, timers and results.
//!
//! Used by `super::engine`, as the one native function of a script context, on the view's script
//! queue, and by `web_kit::pages` for the scripts of real pages. Each question goes to the main thread and the script waits for the app's answer.
//!
//! Main parts, in order: the native function, waiting for the app, panels, script messages, windows
//! and timers.

use std::sync::mpsc::channel;

use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::{later, script_content, tell};
use crate::apple::screens::web_pages::{Answer, FrameMessage};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple::shared::{answer_blocks, counted};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{self, block_release, BlockHeader};
use crate::loader::symbols;

use super::engine::{calls, with_running, Outcome};
use super::{json_of, value_of};
use crate::apple::services::web_kit::loading::{self, History, Source};
use crate::apple::services::web_kit::{self, values};

/// The `__host(kind, json)` function of a script context.
pub(super) extern "C" fn call(
    context: usize,
    _function: usize,
    _this: usize,
    count: usize,
    arguments: *const usize,
    _exception: *mut usize,
) -> usize {
    if count < 2 || arguments.is_null() {
        return 0;
    }
    // SAFETY: the engine passes `count` values at `arguments`.
    let arguments = unsafe { std::slice::from_raw_parts(arguments, count) };
    let kind = calls().text_of(context, arguments[0]);
    let json = calls().text_of(context, arguments[1]);
    let answer = handle(&kind, json);
    calls().string_value(context, &answer)
}

fn handle(kind: &str, json: String) -> String {
    let Some((view, world)) = with_running(|running| (running.view, running.world)) else {
        return String::new();
    };
    match kind {
        "alert" => {
            wait_for(move |answer| panel(view, Panel::Alert, json, answer));
            String::new()
        }
        "confirm" => {
            wait_for(move |answer| panel(view, Panel::Confirm, json, answer)).unwrap_or_else(|| "false".to_string())
        }
        "prompt" => {
            wait_for(move |answer| panel(view, Panel::Prompt, json, answer)).unwrap_or_else(|| "null".to_string())
        }
        "message" => wait_for(move |answer| message(view, world, json, answer)).unwrap_or_default(),
        "result" | "failed" => {
            let failed = kind == "failed";
            with_running(|running| {
                let first = json.strip_prefix('[').and_then(|inner| inner.strip_suffix(']'));
                let first = first.unwrap_or("null").to_string();
                running.awaited = Some(if failed {
                    Outcome::Failed(first)
                } else {
                    Outcome::Value(Some(first))
                });
            });
            String::new()
        }
        "console" => {
            crate::log!("web view console: {json}");
            String::new()
        }
        "timer" => {
            timer(view, world, &json);
            String::new()
        }
        _ => {
            let kind = kind.to_string();
            later(move || window_call(view, &kind, &json));
            String::new()
        }
    }
}

/// Runs `ask` on the main thread and waits until the app answers; nothing when it drops the question.
fn wait_for(ask: impl FnOnce(Answer) + Send + 'static) -> Option<String> {
    let (sender, receiver) = channel();
    let answer = Answer::new(move |text| {
        let _ = sender.send(text);
    });
    later(move || ask(answer));
    receiver.recv().ok().flatten()
}

/// The texts of a JSON list, as objects.
fn texts(json: &str) -> Vec<Id> {
    collections::array_items(value_of(json))
}

#[derive(Clone, Copy)]
pub(in crate::apple::services::web_kit) enum Panel {
    Alert,
    Confirm,
    Prompt,
}

pub(in crate::apple::services::web_kit) fn panel(view: Id, panel: Panel, json: String, answer: Answer) {
    let delegate = runtime::send(view, "UIDelegate", &[]);
    let selector = match panel {
        Panel::Alert => "webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:",
        Panel::Confirm => "webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:",
        Panel::Prompt => {
            "webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:"
        }
    };
    if delegate == 0 || !runtime::responds(delegate, selector) {
        return drop(answer);
    }
    let words = texts(&json);
    let message = words.first().copied().unwrap_or(0);
    let frame = values::main_frame(view, loading::request_of(view));
    let block = answer_blocks::answer_block(Box::new(move |[first, ..]| {
        let told = match panel {
            Panel::Alert => String::new(),
            Panel::Confirm => (first & 0xFF != 0).to_string(),
            Panel::Prompt => match first {
                0 => "null".to_string(),
                text => json_of(text),
            },
        };
        answer.give(told);
    }));
    match panel {
        Panel::Prompt => {
            let usual = words.get(1).copied().unwrap_or(0);
            runtime::send(delegate, selector, &[view, message, usual, frame, block])
        }
        _ => runtime::send(delegate, selector, &[view, message, frame, block]),
    };
    block_release(block as *mut BlockHeader);
}

pub(in crate::apple::services::web_kit) fn message(view: Id, world: Id, json: String, answer: Answer) {
    message_from_frame(
        view,
        FrameMessage {
            world,
            is_main_frame: true,
            frame_key: "main".to_string(),
            origin: String::new(),
            url: String::new(),
            json,
        },
        answer,
    );
}

pub(in crate::apple::services::web_kit) fn message_from_frame(view: Id, info: FrameMessage, answer: Answer) {
    let parts = texts(&info.json);
    let (Some(&name), Some(&body)) = (parts.first(), parts.get(1)) else {
        return drop(answer);
    };
    let world = if info.world == 0 {
        script_content::world_of_pages()
    } else {
        info.world
    };
    let configuration = runtime::send(view, "configuration", &[]);
    let controller = runtime::send(configuration, "userContentController", &[]);
    let handler = script_content::handler(controller, world, &string::get(name));
    if handler == 0 {
        return drop(answer);
    }
    // Use only browser-verified frame identity, origin, and URL reported by Android.
    let frame_request = if !info.url.is_empty() {
        let url = web_kit::url_of(&info.url);
        if url != 0 {
            runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url])
        } else {
            loading::request_of(view)
        }
    } else if info.is_main_frame {
        loading::request_of(view)
    } else if !info.origin.is_empty() && info.origin != "null" {
        let url = web_kit::url_of(&info.origin);
        if url != 0 {
            runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url])
        } else {
            0
        }
    } else {
        0
    };
    let frame = values::frame_info(view, frame_request, info.is_main_frame, &info.frame_key, &info.origin);
    let message = web_kit::autoreleased("WKScriptMessage");
    property_set_object(message, "messageName", name);
    property_set_object(message, "messageBody", body);
    property_set(message, "messageWebView", view as u64);
    property_set_object(message, "messageWorld", world);
    property_set_object(message, "messageFrame", frame);
    let with_reply = "userContentController:didReceiveScriptMessage:replyHandler:";
    if runtime::responds(handler, with_reply) {
        let block = answer_blocks::answer_block(Box::new(move |[reply, error, _]| {
            let told = match error {
                0 => format!("{{\"reply\":{}}}", json_of(reply)),
                error => format!("{{\"error\":{}}}", json_of(error)),
            };
            answer.give(told);
        }));
        runtime::send(handler, with_reply, &[controller, message, block]);
        block_release(block as *mut BlockHeader);
    } else {
        answer.give(String::new());
        tell(
            handler,
            "userContentController:didReceiveScriptMessage:",
            &[controller, message],
        );
    }
}

/// Windows, navigation and closing, which the script does not wait for.
pub(in crate::apple::services::web_kit) fn window_call(view: Id, kind: &str, json: &str) {
    let ui_delegate = runtime::send(view, "UIDelegate", &[]);
    let request_for = |words: &[Id]| {
        let address = words.first().map(|&word| string::get(word)).unwrap_or_default();
        let base = runtime::send(view, "URL", &[]);
        let url = runtime::send(
            runtime::class_named("NSURL"),
            "URLWithString:relativeToURL:",
            &[web_kit::text(&address), base],
        );
        let url = runtime::send(url, "absoluteURL", &[]);
        runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url])
    };
    match kind {
        "navigate" => {
            let request = request_for(&texts(json));
            loading::start(view, request, Source::Request, History::Push, loading::OTHER);
        }
        "reload" => {
            runtime::send(view, "reload", &[]);
        }
        "close" => {
            tell(ui_delegate, "webViewDidClose:", &[view]);
        }
        "open" => {
            let selector = "webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:";
            if ui_delegate == 0 || !runtime::responds(ui_delegate, selector) {
                return;
            }
            let request = request_for(&texts(json));
            let action = web_kit::autoreleased("WKNavigationAction");
            property_set_object(action, "request", request);
            property_set_object(
                action,
                "sourceFrame",
                values::main_frame(view, loading::request_of(view)),
            );
            let configuration = runtime::send(view, "configuration", &[]);
            let features = web_kit::autoreleased("WKWindowFeatures");
            let made = runtime::send(ui_delegate, selector, &[view, configuration, action, features]);
            if made != 0 {
                runtime::send(made, "loadRequest:", &[request]);
            }
        }
        _ => {}
    }
}

/// Fires a script's timer on the view's script queue after its wait.
fn timer(view: Id, world: Id, json: &str) {
    let mut parts = json.trim_matches(['[', ']']).split(',');
    let id: u64 = parts.next().and_then(|id| id.parse().ok()).unwrap_or(0);
    let wait: f64 = parts.next().and_then(|wait| wait.parse().ok()).unwrap_or(0.0);
    let (Some((time, _)), Some((after, _))) = (symbols::lookup("dispatch_time"), symbols::lookup("dispatch_after"))
    else {
        return;
    };
    // SAFETY: both are our registered dispatch functions, used with their C signatures.
    let (time, after): (extern "C" fn(u64, i64) -> u64, extern "C" fn(u64, usize, usize)) =
        unsafe { (std::mem::transmute(time), std::mem::transmute(after)) };
    counted::retain(view);
    let block = mach::closure_block(Box::new(move || {
        later(move || {
            super::fire(view, world, id);
            counted::release(view);
        });
    }));
    let delay = (wait.max(0.0) * 1_000_000.0) as i64;
    after(time(0, delay), mach::dispatch_get_global_queue(0, 0), block);
    block_release(block as *mut BlockHeader);
}
