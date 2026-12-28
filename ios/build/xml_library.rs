//! Builds libxml2 (`vendor/libxml2`), the XML library iPhones ship, for the 64-bit games.
//!
//! Used by `parts/base/build.rs`. Uses the `cc` crate; `src/apple/core_data/xml_library.rs` hands its functions out.
//!
//! Main parts, in order: `build`.

use std::path::Path;

/// Compiles the library with what is on in its own `config.h` and `xmlversion.h`.
pub fn build(vendor: &Path) {
    let root = vendor.join("libxml2");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut build = cc::Build::new();
    for folder in [root.clone(), root.join("gamebridge")] {
        let mut sources: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "c"))
            .collect();
        sources.sort();
        build.files(sources);
    }
    build
        .include(&root)
        .include(root.join("include"))
        .define("HAVE_CONFIG_H", None)
        .flag("-fvisibility=hidden")
        .flag("-mno-outline-atomics")
        .flag("-w")
        .opt_level(2)
        .compile("gamebridge_xml2");
}
