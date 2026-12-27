//! Content rule lists: compiling their JSON, keeping them across starts and applying them to loads.
//!
//! Used by `super::{loading, cookies}` for what a list blocks and `super` for registration. Uses the
//! `regex` crate for URL filters and `NSJSONSerialization` to read the rules.
//!
//! Main parts, in order: compiled rules, `register`, the store's calls, the controller's lists and
//! judging an address.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use regex::{Regex, RegexBuilder};

use crate::apple::core_data::{collections, data, foundation, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

use super::{answer_later, refusal_of};

/// `WKErrorContentRuleListStoreCompileFailed`, `...LookUpFailed` and `...RemoveFailed`.
const COMPILE_FAILED: isize = 6;
const LOOK_UP_FAILED: isize = 7;
const REMOVE_FAILED: isize = 8;

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Block,
    BlockCookies,
    IgnorePrevious,
    MakeHttps,
    /// Hiding parts of a page needs a page tree, which a page shown as text has not.
    Hide,
}

struct Rule {
    url: Regex,
    action: Action,
    /// Kinds of loads it is for; empty means all.
    kinds: Vec<String>,
    loads: Vec<String>,
    if_domain: Vec<String>,
    unless_domain: Vec<String>,
    if_top: Vec<Regex>,
}

/// What the lists say about one address.
#[derive(Default)]
pub(super) struct Verdict {
    pub blocked: bool,
    pub without_cookies: bool,
    pub secure: bool,
}

static COMPILED: Mutex<Option<HashMap<Id, Arc<Vec<Rule>>>>> = Mutex::new(None);

pub(super) fn register() {
    let list = define_class("WKContentRuleList", "NSObject", 8);
    methods(list, &[("identifier", identifier as usize)]);
    let store = define_class("WKContentRuleListStore", "NSObject", 8);
    class_methods(
        store,
        &[
            ("defaultStore", default_store as usize),
            ("storeWithURL:", store_at as usize),
        ],
    );
    methods(
        store,
        &[
            (
                "compileContentRuleListForIdentifier:encodedContentRuleList:completionHandler:",
                compile as usize,
            ),
            (
                "lookUpContentRuleListForIdentifier:completionHandler:",
                look_up as usize,
            ),
            ("removeContentRuleListForIdentifier:completionHandler:", remove as usize),
            ("getAvailableContentRuleListIdentifiers:", available as usize),
        ],
    );
    methods(
        runtime::class_named("WKUserContentController"),
        &[
            ("addContentRuleList:", add_list as usize),
            ("removeContentRuleList:", remove_list as usize),
            ("removeAllContentRuleLists", remove_all as usize),
        ],
    );
}

// ----- Reading rules -----

fn entry(dictionary: Id, name: &str) -> Id {
    collections::dictionary_named(dictionary, name)
}

fn texts(list: Id) -> Vec<String> {
    collections::array_items(list).into_iter().map(string::get).collect()
}

fn pattern(text: &str, keep_case: bool) -> Result<Regex, String> {
    RegexBuilder::new(text)
        .case_insensitive(!keep_case)
        .build()
        .map_err(|problem| format!("the URL filter \"{text}\" is not valid: {problem}"))
}

fn rule(object: Id) -> Result<Rule, String> {
    let (trigger, action) = (entry(object, "trigger"), entry(object, "action"));
    if trigger == 0 || action == 0 {
        return Err("a rule needs a trigger and an action".to_string());
    }
    let filter = entry(trigger, "url-filter");
    if filter == 0 {
        return Err("a trigger needs a url-filter".to_string());
    }
    let keep_case = entry(trigger, "url-filter-is-case-sensitive");
    let keep_case = keep_case != 0 && runtime::send(keep_case, "boolValue", &[]) & 0xFF != 0;
    let kind = match string::get(entry(action, "type")).as_str() {
        "block" => Action::Block,
        "block-cookies" => Action::BlockCookies,
        "ignore-previous-rules" => Action::IgnorePrevious,
        "make-https" => Action::MakeHttps,
        "css-display-none" => Action::Hide,
        other => return Err(format!("\"{other}\" is not an action")),
    };
    let top = texts(entry(trigger, "if-top-url"));
    Ok(Rule {
        url: pattern(&string::get(filter), keep_case)?,
        action: kind,
        kinds: texts(entry(trigger, "resource-type")),
        loads: texts(entry(trigger, "load-type")),
        if_domain: texts(entry(trigger, "if-domain")),
        unless_domain: texts(entry(trigger, "unless-domain")),
        if_top: top
            .iter()
            .map(|text| pattern(text, keep_case))
            .collect::<Result<_, _>>()?,
    })
}

fn rules_of(json: &str) -> Result<Vec<Rule>, String> {
    let held = data::make(json.as_bytes());
    let parsed = runtime::send(
        runtime::class_named("NSJSONSerialization"),
        "JSONObjectWithData:options:error:",
        &[held, 0, 0],
    );
    counted::release(held);
    if parsed == 0 || !collections::is_array(parsed) {
        return Err("the list is not a JSON array of rules".to_string());
    }
    let items = collections::array_items(parsed);
    if items.is_empty() {
        return Err("the list has no rules".to_string());
    }
    items.into_iter().map(rule).collect()
}

fn made_list(name: &str, rules: Vec<Rule>) -> Id {
    let list = super::new_of("WKContentRuleList");
    let held = string::make(name);
    property_set_object(list, "listName", held);
    counted::release(held);
    COMPILED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(list, Arc::new(rules));
    counted::track(list, forget_list);
    counted::autorelease(list)
}

fn forget_list(list: Id) {
    if let Some(compiled) = COMPILED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        compiled.remove(&list);
    }
    runtime::object_finished(list);
}

extern "C" fn identifier(this: Id, _: Sel) -> Id {
    property_get(this, "listName").unwrap_or(0) as Id
}

// ----- The store -----

fn store_in(folder: &str) -> Id {
    let store = super::autoreleased("WKContentRuleListStore");
    let held = string::make(folder);
    property_set_object(store, "storeFolder", held);
    counted::release(held);
    store
}

extern "C" fn default_store(_: Class, _: Sel) -> Id {
    static STORE: std::sync::OnceLock<Id> = std::sync::OnceLock::new();
    *STORE.get_or_init(|| {
        counted::retain(store_in(&format!(
            "{}/Library/WebKit/ContentRuleLists",
            foundation::home()
        )))
    })
}

extern "C" fn store_at(_: Class, _: Sel, url: Id) -> Id {
    store_in(&string::get(runtime::send(url, "path", &[])))
}

fn folder_of(store: Id) -> String {
    string::get(property_get(store, "storeFolder").unwrap_or(0) as Id)
}

/// The file of an identifier, with its letters written as numbers so any name is safe.
fn file_of(store: Id, name: &str) -> String {
    let coded: String = name.bytes().map(|byte| format!("{byte:02x}")).collect();
    format!("{}/{coded}.json", folder_of(store))
}

fn answer(handler: usize, list: Id, failure: Option<(isize, String)>) {
    let error = failure.map_or(0, |(code, text)| refusal_of(code, &text));
    answer_later(handler, [list, error, 0], &[list, error]);
}

extern "C" fn compile(this: Id, _: Sel, name: Id, json: Id, handler: usize) {
    let (name, json) = (string::get(name), string::get(json));
    let rules = match rules_of(&json) {
        Ok(rules) => rules,
        Err(problem) => return answer(handler, 0, Some((COMPILE_FAILED, problem))),
    };
    let kept = std::fs::create_dir_all(folder_of(this)).and_then(|()| std::fs::write(file_of(this, &name), json));
    if let Err(problem) = kept {
        crate::log!("content rule list \"{name}\" is not kept for the next start: {problem}");
    }
    answer(handler, made_list(&name, rules), None);
}

extern "C" fn look_up(this: Id, _: Sel, name: Id, handler: usize) {
    let name = string::get(name);
    let rules = std::fs::read_to_string(file_of(this, &name))
        .ok()
        .and_then(|json| rules_of(&json).ok());
    match rules {
        Some(rules) => answer(handler, made_list(&name, rules), None),
        None => answer(handler, 0, Some((LOOK_UP_FAILED, format!("no list \"{name}\"")))),
    }
}

/// `void (^)(NSError *)`.
extern "C" fn remove(this: Id, _: Sel, name: Id, handler: usize) {
    let name = string::get(name);
    let error = match std::fs::remove_file(file_of(this, &name)) {
        Ok(()) => 0,
        Err(problem) => refusal_of(REMOVE_FAILED, &format!("\"{name}\" can't be removed: {problem}")),
    };
    answer_later(handler, [error, 0, 0], &[error]);
}

extern "C" fn available(this: Id, _: Sel, handler: usize) {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(folder_of(this)).into_iter().flatten().flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        let Some(coded) = file.strip_suffix(".json") else {
            continue;
        };
        let bytes: Vec<u8> = (0..coded.len() / 2)
            .filter_map(|place| u8::from_str_radix(coded.get(place * 2..place * 2 + 2)?, 16).ok())
            .collect();
        names.push(String::from_utf8_lossy(&bytes).into_owned());
    }
    names.sort();
    let names: Vec<Id> = names.iter().map(|name| string::hand_out(name)).collect();
    answer_later(handler, [collections::array_autoreleased(&names), 0, 0], &[]);
}

// ----- The controller's lists -----

fn lists_of(controller: Id) -> Vec<Id> {
    match property_get(controller, "contentRuleLists") {
        Some(lists) if lists != 0 => collections::array_items(lists as Id),
        _ => Vec::new(),
    }
}

fn keep_lists(controller: Id, lists: &[Id]) {
    let held = collections::array_from(lists);
    property_set_object(controller, "contentRuleLists", held);
    counted::release(held);
}

extern "C" fn add_list(this: Id, _: Sel, list: Id) {
    let mut lists = lists_of(this);
    if list != 0 && !lists.contains(&list) {
        lists.push(list);
        keep_lists(this, &lists);
    }
}

extern "C" fn remove_list(this: Id, _: Sel, list: Id) {
    let mut lists = lists_of(this);
    lists.retain(|&kept| kept != list);
    keep_lists(this, &lists);
}

extern "C" fn remove_all(this: Id, _: Sel) {
    keep_lists(this, &[]);
}

// ----- Judging -----

/// Whether `domain` is one of `wanted`; "*" before a name also takes its subdomains.
fn among(domain: &str, wanted: &[String]) -> bool {
    wanted.iter().any(|entry| {
        let entry = entry.to_ascii_lowercase();
        match entry.strip_prefix('*') {
            Some(parent) => domain == parent || domain.ends_with(&format!(".{parent}")),
            None => domain == entry,
        }
    })
}

/// What the view's lists say about loading `address` as a `kind` of resource.
pub(super) fn judge(view: Id, address: &str, kind: &str) -> Verdict {
    let configuration = runtime::send(view, "configuration", &[]);
    let controller = runtime::send(configuration, "userContentController", &[]);
    let host = gamebridge_offline::http::split_url(address)
        .map(|(_, host, _, _)| host.to_ascii_lowercase())
        .unwrap_or_default();
    let mut verdict = Verdict::default();
    for list in lists_of(controller) {
        let rules = COMPILED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .and_then(|compiled| compiled.get(&list).cloned());
        let Some(rules) = rules else {
            continue;
        };
        let mut from_list = Verdict::default();
        for rule in rules.iter() {
            let fits = rule.url.is_match(address)
                && (rule.kinds.is_empty() || rule.kinds.iter().any(|wanted| wanted == kind))
                // The page a program asks for is its own site's.
                && (rule.loads.is_empty() || rule.loads.iter().any(|wanted| wanted == "first-party"))
                && (rule.if_domain.is_empty() || among(&host, &rule.if_domain))
                && (rule.unless_domain.is_empty() || !among(&host, &rule.unless_domain))
                && (rule.if_top.is_empty() || rule.if_top.iter().any(|top| top.is_match(address)));
            if !fits {
                continue;
            }
            match rule.action {
                Action::Block => from_list.blocked = true,
                Action::BlockCookies => from_list.without_cookies = true,
                Action::MakeHttps => from_list.secure = true,
                Action::IgnorePrevious => from_list = Verdict::default(),
                Action::Hide => {}
            }
        }
        verdict.blocked |= from_list.blocked;
        verdict.without_cookies |= from_list.without_cookies;
        verdict.secure |= from_list.secure;
    }
    verdict
}
