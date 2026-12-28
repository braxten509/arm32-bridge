//! `#[own_test]`: puts a test on the list that `ios-run own-tests` runs.
//!
//! Used by the test files of every part of the iPhone layer, which are only compiled with the feature
//! `own_tests`. The list is a section of the finished program; `own_tests.rs` reads it. So one build
//! holds the program and its tests, and changing one part does not build the others again.
//!
//! Main parts, in order: `own_test` and the search for the function's name.

use proc_macro::{TokenStream, TokenTree};

/// Marks `fn name()` as a test. `#[own_test(ignore)]` leaves it out unless `--ignored` asks for it.
#[proc_macro_attribute]
pub fn own_test(arguments: TokenStream, function: TokenStream) -> TokenStream {
    let ignored = arguments.to_string() == "ignore";
    let Some(name) = name_of(&function) else {
        return "compile_error!(\"own_test marks functions only\");".parse().unwrap();
    };
    let entry = format!(
        "const _: () = {{
            #[used]
            #[link_section = \"own_tests\"]
            static ENTRY: crate::own_tests::OwnTest = crate::own_tests::OwnTest {{
                name: concat!(module_path!(), \"::{name}\"),
                run: {name},
                ignored: {ignored},
            }};
        }};"
    );
    let mut marked = function;
    marked.extend(entry.parse::<TokenStream>().unwrap());
    marked
}

fn name_of(function: &TokenStream) -> Option<String> {
    let mut tokens = function.clone().into_iter();
    tokens.find(|token| matches!(token, TokenTree::Ident(word) if word.to_string() == "fn"))?;
    Some(tokens.next()?.to_string())
}
