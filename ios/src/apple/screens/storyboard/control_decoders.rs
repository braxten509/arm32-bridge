//! `-initWithCoder:` decoders for scrollable views, text inputs, controls, buttons, and tables.
//!
//! Used by `super::register` to attach decoding methods to `UIScrollView`, `UITextField`,
//! `UITextView`, `UIActivityIndicatorView`, `UISlider`, `UIWebView`, `UITableView`,
//! `UITableViewCell`, `UIControl`, `UIButton`, and `UIButtonContent`.
//!
//! Uses `super::coder`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::screens::{controls, tables, views}`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: instance-size constant, `register`, scroll and text decoders, spinner/
//! slider/web decoders, table/cell decoders, and control/button decoders.

use super::coder::{
    bool_for, contains, decode_bool, decode_double, decode_insets, decode_size, decoder_send, double_for, get_id,
    integer_for, object_for, own_send, own_send_double, own_send_float, own_send_insets, own_send_size, send_with,
    super_init_with_coder,
};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::views::{built_for_ios6, property_get, property_set, property_set_object, view_state};
use crate::apple::screens::{controls, tables};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::linked_sdk::built_with_sdk_at_least;

const ROOT_INSTANCE_SIZE: usize = 8;

/// Registers `-initWithCoder:` methods for controls, text inputs, scroll views, tables, and buttons.
pub(super) fn register() {
    for (class, decoder) in [
        ("UITableView", table_init_with_coder as usize),
        ("UITableViewCell", cell_init_with_coder as usize),
        ("UIControl", control_init_with_coder as usize),
        ("UIButton", button_init_with_coder as usize),
        ("UIScrollView", scroll_init_with_coder as usize),
        ("UITextField", text_field_init_with_coder as usize),
        ("UITextView", text_view_init_with_coder as usize),
        ("UIActivityIndicatorView", spinner_init_with_coder as usize),
        ("UISlider", slider_init_with_coder as usize),
        ("UIWebView", web_view_init_with_coder as usize),
        ("UISearchBar", search_bar_init_with_coder as usize),
        ("UITabBarItem", tab_bar_item_init_with_coder as usize),
        ("UINavigationController", nav_controller_init_with_coder as usize),
        ("UITabBarController", tab_controller_init_with_coder as usize),
    ] {
        methods(runtime::class_named(class), &[("initWithCoder:", decoder)]);
    }
    let button_content = define_class("UIButtonContent", "NSObject", ROOT_INSTANCE_SIZE);
    methods(
        button_content,
        &[("initWithCoder:", button_content_init_with_coder as usize)],
    );
}

/// `-[UISearchBar initWithCoder:]`: decodes text, placeholder, prompt, and cancel button state.
extern "C" fn search_bar_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UISearchBar", coder);
    if this == 0 {
        return 0;
    }
    for (key, setter) in [
        ("UIText", "setText:"),
        ("UIPlaceholder", "setPlaceholder:"),
        ("UIPrompt", "setPrompt:"),
    ] {
        if let Some(value) = object_for(coder, key) {
            own_send(this, setter, &[value]);
        }
    }
    if let Some(show) = bool_for(coder, "UIShowsCancelButton") {
        own_send(this, "setShowsCancelButton:", &[usize::from(show)]);
    }
    this
}

/// `-[UITabBarItem initWithCoder:]`: decodes title, badge value, image, and tag.
extern "C" fn tab_bar_item_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    if this == 0 {
        return 0;
    }
    for (key, setter) in [
        ("UITitle", "setTitle:"),
        ("UIBadgeValue", "setBadgeValue:"),
        ("UIImage", "setImage:"),
        ("UISelectedImage", "setSelectedImage:"),
    ] {
        if let Some(value) = object_for(coder, key) {
            own_send(this, setter, &[value]);
        }
    }
    if let Some(tag) = integer_for(coder, "UITag") {
        own_send(this, "setTag:", &[tag as usize]);
    }
    this
}

/// `-[UINavigationController initWithCoder:]`: decodes child view controllers and bar visibility.
extern "C" fn nav_controller_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UINavigationController", coder);
    if this == 0 {
        return 0;
    }
    if let Some(hidden) = bool_for(coder, "UINavigationBarHidden") {
        own_send(this, "setNavigationBarHidden:", &[usize::from(hidden)]);
    }
    if let Some(shown) = bool_for(coder, "UIToolbarShown") {
        own_send(this, "setToolbarHidden:", &[usize::from(!shown)]);
    }
    super::bar_decoders::apply_controller_bar(this, coder, "UINavigationBar", "navigationBar");
    super::bar_decoders::apply_controller_bar(this, coder, "UIToolbar", "toolbar");
    if let Some(controllers) =
        object_for(coder, "UIViewControllers").or_else(|| object_for(coder, "UIChildViewControllers"))
    {
        own_send(this, "setViewControllers:", &[controllers]);
    }
    this
}

/// `-[UITabBarController initWithCoder:]`: decodes child view controllers and initial tab selection.
extern "C" fn tab_controller_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UITabBarController", coder);
    if this == 0 {
        return 0;
    }
    super::bar_decoders::apply_controller_bar(this, coder, "UITabBar", "tabBar");
    if let Some(controllers) =
        object_for(coder, "UIViewControllers").or_else(|| object_for(coder, "UIChildViewControllers"))
    {
        own_send(this, "setViewControllers:", &[controllers]);
    }
    if let Some(index) = integer_for(coder, "UISelectedIndex") {
        if index >= 0 {
            own_send(this, "setSelectedIndex:", &[index as usize]);
        }
    }
    this
}

/// `-[UIScrollView initWithCoder:]`: decodes paging, bounce, indicators, content size, and zoom.
extern "C" fn scroll_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UIScrollView", coder);
    if this == 0 {
        return 0;
    }
    for (key, setter) in [
        ("UIPagingEnabled", "setPagingEnabled:"),
        ("UIDirectionalLockEnabled", "setDirectionalLockEnabled:"),
        ("UIBouncesZoom", "setBouncesZoom:"),
        ("UIAlwaysBounceVertical", "setAlwaysBounceVertical:"),
        ("UIAlwaysBounceHorizontal", "setAlwaysBounceHorizontal:"),
        ("UIBounceEnabled", "setBounces:"),
        ("UIShowsHorizontalScrollIndicator", "setShowsHorizontalScrollIndicator:"),
        ("UIShowsVerticalScrollIndicator", "setShowsVerticalScrollIndicator:"),
        ("UIDelaysContentTouches", "setDelaysContentTouches:"),
        ("UICanCancelContentTouches", "setCanCancelContentTouches:"),
        (
            "UIScrollViewIndicatorInsetAdjustmentBehavior",
            "setAutomaticallyAdjustsScrollIndicatorInsets:",
        ),
        ("UIScrollsToTop", "setScrollsToTop:"),
    ] {
        if let Some(value) = bool_for(coder, key) {
            own_send(this, setter, &[value as usize]);
        }
    }
    if let Some(disabled) = bool_for(coder, "UIScrollDisabled") {
        own_send(this, "setScrollEnabled:", &[!disabled as usize]);
    }
    if contains(coder, "UIContentSize") {
        own_send_size(this, "setContentSize:", decode_size(coder, "UIContentSize"));
    }
    for (key, setter) in [
        ("UIContentInset", "setContentInset:"),
        ("UIScrollIndicatorInsets", "setScrollIndicatorInsets:"),
    ] {
        if contains(coder, key) {
            own_send_insets(this, setter, decode_insets(coder, key));
        }
    }
    if let Some(style) = integer_for(coder, "UIIndicatorStyle") {
        own_send(this, "setIndicatorStyle:", &[style as usize]);
    }
    for (key, setter) in [
        ("UIKeyboardDismissMode", "setKeyboardDismissMode:"),
        (
            "UIScrollViewContentInsetAdjustmentBehavior",
            "setContentInsetAdjustmentBehavior:",
        ),
    ] {
        if let Some(value) = integer_for(coder, key) {
            own_send(this, setter, &[value as usize]);
        }
    }
    for (key, setter) in [
        ("UIMinimumZoomScale", "setMinimumZoomScale:"),
        ("UIMaximumZoomScale", "setMaximumZoomScale:"),
    ] {
        if let Some(scale) = double_for(coder, key) {
            own_send_double(this, setter, scale);
        }
    }
    if let Some(delegate) = object_for(coder, "UIDelegate") {
        own_send(this, "setDelegate:", &[delegate]);
    }
    this
}

/// Decodes text appearance and `UITextInputTraits` shared by `UITextField` and `UITextView`.
///
/// Matches UIKit dispatch rules: font, text, and alignment always go by message; text color goes
/// by message on text views (direct on text fields); keyboard traits go by message on text fields.
fn decode_text(this: Id, coder: Id, field: bool) {
    for (key, setter, by_message) in [
        ("UIFont", "setFont:", true),
        ("UITextColor", "setTextColor:", !field),
        ("UIText", "setText:", true),
        ("UIAttributedText", "setAttributedText:", true),
    ] {
        if let Some(value) = object_for(coder, key) {
            decoder_send(this, setter, &[value], by_message);
        }
    }
    if let Some(value) = integer_for(coder, "UITextAlignment") {
        decoder_send(this, "setTextAlignment:", &[value as usize], true);
    }
    for (key, setter) in [
        ("UIAutocapitalizationType", "setAutocapitalizationType:"),
        ("UIAutocorrectionType", "setAutocorrectionType:"),
        ("UISpellCheckingType", "setSpellCheckingType:"),
        ("UISmartQuotesType", "setSmartQuotesType:"),
        ("UISmartDashesType", "setSmartDashesType:"),
        ("UISmartInsertDeleteType", "setSmartInsertDeleteType:"),
        ("UIKeyboardType", "setKeyboardType:"),
        ("UIKeyboardAppearance", "setKeyboardAppearance:"),
        ("UIReturnKeyType", "setReturnKeyType:"),
    ] {
        if let Some(value) = integer_for(coder, key) {
            decoder_send(this, setter, &[value as usize], field);
        }
    }
    for (key, setter) in [
        ("UIEnablesReturnKeyAutomatically", "setEnablesReturnKeyAutomatically:"),
        ("UISecureTextEntry", "setSecureTextEntry:"),
        (
            "UIAdjustsFontForContentSizeCategory",
            "setAdjustsFontForContentSizeCategory:",
        ),
    ] {
        if let Some(value) = bool_for(coder, key) {
            decoder_send(this, setter, &[value as usize], field);
        }
    }
}

/// `-[UITextField initWithCoder:]`: decodes shared text traits, placeholder, border, and sizing.
extern "C" fn text_field_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UITextField", coder);
    if this == 0 {
        return 0;
    }
    decode_text(this, coder, true);
    for (key, setter) in [("UIPlaceholder", "setPlaceholder:"), ("UIDelegate", "setDelegate:")] {
        if let Some(value) = object_for(coder, key) {
            own_send(this, setter, &[value]);
        }
    }
    for (key, setter, by_message) in [
        ("UIBorderStyle", "setBorderStyle:", true),
        ("UIClearButtonMode", "setClearButtonMode:", false),
    ] {
        if let Some(value) = integer_for(coder, key) {
            decoder_send(this, setter, &[value as usize], by_message);
        }
    }
    for (key, setter) in [
        ("UIClearsOnBeginEditing", "setClearsOnBeginEditing:"),
        ("UIAdjustsFontSizeToFit", "setAdjustsFontSizeToFitWidth:"),
    ] {
        if let Some(value) = bool_for(coder, key) {
            own_send(this, setter, &[value as usize]);
        }
    }
    if let Some(size) = double_for(coder, "UIMinimumFontSize") {
        own_send_double(this, "setMinimumFontSize:", size);
    }
    this
}

/// `-[UITextView initWithCoder:]`: decodes shared text traits, editability, and data detectors.
extern "C" fn text_view_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UITextView", coder);
    if this == 0 {
        return 0;
    }
    decode_text(this, coder, false);
    if let Some(editable) = bool_for(coder, "UIEditable") {
        decoder_send(this, "setEditable:", &[editable as usize], true);
    }
    if let Some(types) = integer_for(coder, "UIDataDetectorTypes") {
        decoder_send(this, "setDataDetectorTypes:", &[types as usize], true);
    }
    if let Some(selectable) = bool_for(coder, "UISelectable") {
        decoder_send(this, "setSelectable:", &[usize::from(selectable)], true);
    }
    this
}

/// `-[UIActivityIndicatorView initWithCoder:]`: decodes spinner style, color, and animating state.
extern "C" fn spinner_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UIActivityIndicatorView", coder);
    if this == 0 {
        return 0;
    }
    if let Some(style) = integer_for(coder, "UIActivityIndicatorViewStyle-Modern")
        .or_else(|| integer_for(coder, "UIActivityIndicatorViewStyle"))
    {
        own_send(this, "setActivityIndicatorViewStyle:", &[style as usize]);
    }
    if let Some(hides) = bool_for(coder, "UIHidesWhenStopped") {
        own_send(this, "setHidesWhenStopped:", &[hides as usize]);
    }
    if let Some(color) = object_for(coder, "UITintColor") {
        own_send(this, "setColor:", &[color]);
    }
    if decode_bool(coder, "UIAnimating") {
        own_send(this, "startAnimating", &[]);
    }
    this
}

/// `-[UISlider initWithCoder:]`: decodes range, value, continuous flag, and track/thumb tint colors.
extern "C" fn slider_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UISlider", coder);
    if this == 0 {
        return 0;
    }
    own_send_float(this, "setMinimumValue:", decode_double(coder, "UIMinValue") as f32);
    own_send_float(
        this,
        "setMaximumValue:",
        double_for(coder, "UIMaxValue").unwrap_or(1.0) as f32,
    );
    own_send_float(this, "setValue:", decode_double(coder, "UIValue") as f32);
    own_send(
        this,
        "setContinuous:",
        &[bool_for(coder, "UIContinuous").unwrap_or(true) as usize],
    );
    for (key, setter) in [
        ("UIMinimumTintColor", "setMinimumTrackTintColor:"),
        ("UIMaximumTintColor", "setMaximumTrackTintColor:"),
        ("UIThumbTintColor", "setThumbTintColor:"),
    ] {
        if let Some(color) = object_for(coder, key) {
            decoder_send(this, setter, &[color], true);
        }
    }
    this
}

/// `-[UIWebView initWithCoder:]`: decodes page scaling, delegate, and data detector types.
extern "C" fn web_view_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UIWebView", coder);
    if this == 0 {
        return 0;
    }
    own_send(
        this,
        "setScalesPageToFit:",
        &[decode_bool(coder, "UIScalesPageToFit") as usize],
    );
    if let Some(delegate) = object_for(coder, "UIDelegate") {
        own_send(this, "setDelegate:", &[delegate]);
    }
    if let Some(types) = integer_for(coder, "UIDataDetectorTypes") {
        decoder_send(this, "setDataDetectorTypes:", &[types as usize], true);
    }
    this
}

/// `-[UITableView initWithCoder:]`: decodes row height, separator, scrolling, and prototype cell nibs.
extern "C" fn table_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    if let Some(style) = integer_for(coder, "UITableViewStyle").or_else(|| integer_for(coder, "UIStyle")) {
        property_set(this, "style", style as u64);
    }
    let this = super_init_with_coder(this, "UITableView", coder);
    if this == 0 {
        return 0;
    }
    if let Some(height) = double_for(coder, "UIRowHeight") {
        property_set(this, "rowHeight", height.to_bits());
    }
    if let Some(style) =
        integer_for(coder, "UISeparatorStyleIOS5AndLater").or_else(|| integer_for(coder, "UISeparatorStyle"))
    {
        property_set(this, "separatorStyle", style as u64);
    }
    for (key, setter) in [
        ("UISectionHeaderHeight", "setSectionHeaderHeight:"),
        ("UISectionFooterHeight", "setSectionFooterHeight:"),
        ("UIEstimatedRowHeight", "setEstimatedRowHeight:"),
        ("UIEstimatedSectionHeaderHeight", "setEstimatedSectionHeaderHeight:"),
        ("UIEstimatedSectionFooterHeight", "setEstimatedSectionFooterHeight:"),
        ("UIFillerRowHeight", "setFillerRowHeight:"),
        ("UISectionHeaderTopPadding", "setSectionHeaderTopPadding:"),
    ] {
        if let Some(value) = double_for(coder, key) {
            own_send_double(this, setter, value);
        }
    }
    for (key, setter) in [
        ("UITableHeaderView", "setTableHeaderView:"),
        ("UITableFooterView", "setTableFooterView:"),
        ("UISeparatorColor", "setSeparatorColor:"),
        ("UIBackgroundView", "setBackgroundView:"),
    ] {
        if let Some(value) = object_for(coder, key) {
            own_send(this, setter, &[value]);
        }
    }
    for (key, setter) in [
        ("UIAllowsSelection", "setAllowsSelection:"),
        ("UIAllowsMultipleSelection", "setAllowsMultipleSelection:"),
        ("UIAllowsSelectionDuringEditing", "setAllowsSelectionDuringEditing:"),
        (
            "UIAllowsMultipleSelectionDuringEditing",
            "setAllowsMultipleSelectionDuringEditing:",
        ),
        ("UIInsetsContentViewsToSafeArea", "setInsetsContentViewsToSafeArea:"),
        ("UIPrefetchingEnabled", "setPrefetchingEnabled:"),
    ] {
        if let Some(value) = bool_for(coder, key) {
            own_send(this, setter, &[usize::from(value)]);
        }
    }
    if let Some(value) = integer_for(coder, "UISeparatorInsetReference") {
        own_send(this, "setSeparatorInsetReference:", &[value as usize]);
    }
    if contains(coder, "UISeparatorInset") {
        own_send_insets(this, "setSeparatorInset:", decode_insets(coder, "UISeparatorInset"));
    }
    if let Some(disabled) = bool_for(coder, "UIScrollDisabled") {
        property_set(this, "scrollEnabled", !disabled as u64);
    }
    let externals = object_for(coder, "UITableViewCellPrototypeNibExternalObjects").unwrap_or(0);
    if let Some(prototypes) = object_for(coder, "UITableViewCellPrototypeNibs") {
        for (identifier, nib) in collections::dictionary_pairs(prototypes) {
            let theirs = if externals == 0 {
                0
            } else {
                collections::dictionary_get(externals, identifier)
            };
            tables::register_nib(this, &string::get(identifier), nib, theirs);
        }
    }
    this
}

/// `-[UITableViewCell initWithCoder:]`: decodes reuse identifier, style, content view, and labels.
extern "C" fn cell_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UITableViewCell", coder);
    if this == 0 {
        return 0;
    }
    if let Some(identifier) = object_for(coder, "UIReuseIdentifier") {
        property_set_object(this, "reuseIdentifier", identifier);
    }
    for (key, stored) in [
        ("UITableViewCellStyle", "cellStyle"),
        ("UISelectionStyle", "selectionStyle"),
        ("UIAccessoryType", "accessoryType"),
        ("UIEditingAccessoryType", "editingAccessoryType"),
        ("UIIndentationLevel", "indentationLevel"),
    ] {
        if let Some(value) = integer_for(coder, key) {
            property_set(this, stored, value as u64);
        }
    }
    if let Some(value) = double_for(coder, "UIIndentationWidth") {
        own_send_double(this, "setIndentationWidth:", value);
    }
    for (key, setter) in [
        ("UIAccessoryView", "setAccessoryView:"),
        ("UIEditingAccessoryView", "setEditingAccessoryView:"),
        ("UIBackgroundView", "setBackgroundView:"),
        ("UISelectedBackgroundView", "setSelectedBackgroundView:"),
        (
            "UIMultipleSelectionBackgroundView",
            "setMultipleSelectionBackgroundView:",
        ),
        ("selectionSegueTemplate", "setSelectionSegueTemplate:"),
        ("accessoryActionSegueTemplate", "setAccessoryActionSegueTemplate:"),
    ] {
        if let Some(value) = object_for(coder, key) {
            own_send(this, setter, &[value]);
        }
    }
    if let Some(content) = object_for(coder, "UIContentView").filter(|&view| view != 0) {
        property_set(this, "contentView", content as u64);
        if view_state(content).superview != this {
            own_send(this, "addSubview:", &[content]);
        }
    }
    let content = runtime::send(this, "contentView", &[]);
    if !built_for_ios6() && built_with_sdk_at_least(11) {
        if property_get(this, "preservesSuperviewLayoutMargins").is_none() {
            property_set(this, "preservesSuperviewLayoutMargins", 1);
        }
        if content != 0 && property_get(content, "preservesSuperviewLayoutMargins").is_none() {
            property_set(content, "preservesSuperviewLayoutMargins", 1);
        }
    }
    let separator_type = runtime::class_named("_UITableViewCellSeparatorView");
    for &child in &view_state(this).subviews {
        if runtime::is_kind_of(child, separator_type) {
            property_set(this, "separatorPart", child as u64);
            break;
        }
    }
    for (key, stored) in [
        ("UITextLabel", "textLabel"),
        ("UIDetailTextLabel", "detailTextLabel"),
        ("UIImageView", "imageView"),
    ] {
        // A view the nib couldn't make (nil) is left out.
        if let Some(view) = object_for(coder, key).filter(|&view| view != 0) {
            property_set(this, stored, view as u64);
            if stored == "textLabel" && !built_for_ios6() && get_id(view, "textColor") == 0 {
                let color = runtime::send(runtime::class_named("UIColor"), "labelColor", &[]);
                own_send(view, "setTextColor:", &[color]);
            }
            if view_state(view).superview == 0 {
                own_send(content, "addSubview:", &[view]);
            }
        }
    }
    this
}

/// `-[UIControl initWithCoder:]`: decodes enabled, selected, and content alignment flags.
extern "C" fn control_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UIControl", coder);
    if this == 0 {
        return 0;
    }
    if let Some(disabled) = bool_for(coder, "UIDisabled") {
        own_send(this, "setEnabled:", &[!disabled as usize]);
    }
    if let Some(selected) = bool_for(coder, "UISelected") {
        own_send(this, "setSelected:", &[selected as usize]);
    }
    for (key, setter) in [
        ("UIContentHorizontalAlignment", "setContentHorizontalAlignment:"),
        ("UIContentVerticalAlignment", "setContentVerticalAlignment:"),
    ] {
        if let Some(value) = integer_for(coder, key) {
            own_send(this, setter, &[value as usize]);
        }
    }
    this
}

/// `-[UIButton initWithCoder:]`: decodes type, insets, title label look, and stateful content.
extern "C" fn button_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UIButton", coder);
    if this == 0 {
        return 0;
    }
    if let Some(kind) = integer_for(coder, "UIButtonType") {
        property_set(this, "buttonType", kind as u64);
    }
    // The title view itself (as -_setFont: makes it), not laid out yet:
    // the game's -layoutSubviews isn't run before its init is done.
    let label = controls::button_title_view(this);
    if label != 0 {
        if let Some(font) = object_for(coder, "UIFont") {
            own_send(label, "setFont:", &[font]);
        }
        if contains(coder, "UITitleShadowOffset") {
            own_send_size(label, "setShadowOffset:", decode_size(coder, "UITitleShadowOffset"));
        }
        if let Some(mode) = integer_for(coder, "UILineBreakMode") {
            own_send(label, "setLineBreakMode:", &[mode as usize]);
        }
    }
    for (key, setter) in [
        ("UIContentEdgeInsets", "setContentEdgeInsets:"),
        ("UITitleEdgeInsets", "setTitleEdgeInsets:"),
        ("UIImageEdgeInsets", "setImageEdgeInsets:"),
    ] {
        if contains(coder, key) {
            own_send_insets(this, setter, decode_insets(coder, key));
        }
    }
    // Older nibs name the shadow setting UIReversesTitleShadowOnHighlight.
    let reverses = bool_for(coder, "UIReversesTitleShadowWhenHighlighted")
        .or_else(|| bool_for(coder, "UIReversesTitleShadowOnHighlight"));
    if let Some(value) = reverses {
        own_send(this, "setReversesTitleShadowWhenHighlighted:", &[value as usize]);
    }
    // UIKit sends this one by message (a game's override hears it); the
    // others it sets in the button itself.
    if let Some(value) = bool_for(coder, "UIShowsTouchWhenHighlighted") {
        send_with(this, "setShowsTouchWhenHighlighted:", value as u8);
    }
    for (key, setter) in [
        ("UIAdjustsImageWhenHighlighted", "setAdjustsImageWhenHighlighted:"),
        ("UIAdjustsImageWhenDisabled", "setAdjustsImageWhenDisabled:"),
    ] {
        if let Some(value) = bool_for(coder, key) {
            own_send(this, setter, &[value as usize]);
        }
    }
    if let Some(tint) = object_for(coder, "UITintColor").filter(|&tint| tint != 0) {
        send_with(this, "setTintColor:", tint);
    }
    // As -_takeContentFromArchivableContent:overrides:, the content goes
    // into the button's table as it is: no setters, so no layout (a game's
    // -layoutSubviews) inside its init; it is laid out once marked.
    if let Some(content) = object_for(coder, "UIButtonStatefulContent") {
        for (state, content) in collections::dictionary_pairs(content) {
            let state = collections::number_as_i64(state) as usize;
            for stored in ["title", "titleColor", "shadowColor", "image", "backgroundImage"] {
                let value = get_id(content, stored);
                if value != 0 {
                    controls::button_take_content(this, stored, state, value);
                }
            }
        }
        own_send(this, "setNeedsLayout", &[]);
    }
    controls::show_ready_made(this, get_id(this, "buttonType") as isize);
    this
}

/// `-[UIButtonContent initWithCoder:]`: decodes one button control state's archived content.
extern "C" fn button_content_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    for (key, stored) in [
        ("UITitle", "title"),
        ("UITitleColor", "titleColor"),
        ("UIShadowColor", "shadowColor"),
        ("UIImage", "image"),
        ("UIBackgroundImage", "backgroundImage"),
    ] {
        if let Some(value) = object_for(coder, key) {
            property_set_object(this, stored, value);
        }
    }
    this
}
