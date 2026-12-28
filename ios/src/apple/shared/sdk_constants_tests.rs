//! Unit tests for auto-generated iOS 6.1 public string, scalar, and size constants.
//!
//! Used by `cargo test` (`gamebridge-ios`) via `super::sdk_constants`. Uses
//! `crate::apple::core_data::string`, `crate::apple::graphics::geometry`, and
//! `crate::loader::{run, symbols}`.
//!
//! Main parts, in order: helpers to read registered host constants, string-value verification,
//! scalar and size constant verification, and total symbol-count check.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Size;
use crate::apple_objects::runtime::Id;
use crate::loader::{run, symbols};

/// Reads the Rust string behind an exported `NSString * const` data symbol.
fn read_string_constant(name: &str) -> String {
    let (address, kind) = symbols::lookup(name).unwrap_or_else(|| panic!("missing data constant {name}"));
    assert_eq!(kind, symbols::Kind::Data, "{name} must be a data symbol");
    let object = unsafe { *(address as *const Id) };
    assert_ne!(object, 0, "{name} must point to a non-null NSString");
    string::get(object)
}

#[own_test]
fn apple_string_constants_match_ios61_values() {
    run::setup();
    assert_eq!(read_string_constant("NSCocoaErrorDomain"), "NSCocoaErrorDomain");
    assert_eq!(
        read_string_constant("NSURLErrorFailingURLErrorKey"),
        "NSErrorFailingURLKey"
    );
    assert_eq!(read_string_constant("NSFontAttributeName"), "NSFont");
    assert_eq!(read_string_constant("NSForegroundColorAttributeName"), "NSColor");
    assert_eq!(read_string_constant("kCATransition"), "transition");
    assert_eq!(read_string_constant("SLServiceTypeTwitter"), "com.apple.social.twitter");
    assert_eq!(read_string_constant("kEAGLColorFormatRGBA8"), "EAGLColorFormat8888");
    assert_eq!(read_string_constant("kEAGLColorFormatRGB565"), "EAGLColorFormat565");
    assert_eq!(
        read_string_constant("UIApplicationOpenSettingsURLString"),
        "app-settings:"
    );
}

#[own_test]
fn apple_scalar_and_size_constants_match_ios61_values() {
    run::setup();
    let (dimension_address, _) =
        symbols::lookup("UITableViewAutomaticDimension").expect("UITableViewAutomaticDimension");
    let dimension = unsafe { *(dimension_address as *const f64) };
    assert_eq!(dimension, -1.0);

    // Handwritten `NSFoundationVersionNumber` (iOS 8.2 = 1142.14) must stay authoritative over iOS 6.1's 993.0.
    let (version_address, _) = symbols::lookup("NSFoundationVersionNumber").expect("NSFoundationVersionNumber");
    let version = unsafe { *(version_address as *const f64) };
    assert_eq!(version, 1142.14);

    let (timeout_address, _) = symbols::lookup("UIMinimumKeepAliveTimeout").expect("UIMinimumKeepAliveTimeout");
    let keep_alive = unsafe { *(timeout_address as *const f64) };
    assert_eq!(keep_alive, 600.0);

    let (trait_address, _) = symbols::lookup("UIAccessibilityTraitAllowsDirectInteraction")
        .expect("UIAccessibilityTraitAllowsDirectInteraction");
    let trait_bits = unsafe { *(trait_address as *const u64) };
    assert_eq!(trait_bits, 8192);

    let (size_address, _) = symbols::lookup("UILayoutFittingCompressedSize").expect("UILayoutFittingCompressedSize");
    let compressed = unsafe { *(size_address as *const Size) };
    assert_eq!((compressed.width, compressed.height), (0.0, 0.0));

    let (rate_address, _) =
        symbols::lookup("UIScrollViewDecelerationRateNormal").expect("UIScrollViewDecelerationRateNormal");
    let deceleration = unsafe { *(rate_address as *const f64) };
    assert!((deceleration - 0.998).abs() < 1e-5, "got {deceleration}");

    let (fast_address, _) =
        symbols::lookup("UIScrollViewDecelerationRateFast").expect("UIScrollViewDecelerationRateFast");
    let fast_deceleration = unsafe { *(fast_address as *const f64) };
    assert!((fast_deceleration - 0.99).abs() < 1e-5, "got {fast_deceleration}");
}

#[own_test]
fn generated_constants_raise_host_symbol_table_past_nine_thousand() {
    run::setup();
    let count = symbols::with(|table| table.len());
    assert!(count > 9_000, "expected > 9,000 registered host symbols, got {count}");
}
