//! Restores collection views and flow layouts from storyboard archives.
//!
//! Used by UINib for collection scenes and reusable prototypes.
//! Uses existing collection view layout and registration methods.
//! Main parts, in order: registration, collection decoding, and flow layout decoding.

use super::coder::{
    bool_for, contains, decode_insets, decode_size, double_for, integer_for, object_for, own_send, own_send_double,
    own_send_insets, own_send_size, super_init_with_coder,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) fn register() {
    for (name, decoder) in [
        ("UICollectionView", collection_init as usize),
        ("UICollectionViewFlowLayout", flow_init as usize),
        ("UICollectionViewController", controller_init as usize),
    ] {
        methods(runtime::class_named(name), &[("initWithCoder:", decoder)]);
    }
}

extern "C" fn collection_init(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UICollectionView", coder);
    if let Some(layout) = object_for(coder, "UICollectionLayout").filter(|&layout| layout != 0) {
        own_send(this, "setCollectionViewLayout:", &[layout]);
    }
    for (key, setter) in [
        ("UIAllowsSelection", "setAllowsSelection:"),
        ("UIAllowsMultipleSelection", "setAllowsMultipleSelection:"),
        ("UICollectionViewPrefetchingEnabled", "setPrefetchingEnabled:"),
    ] {
        if let Some(value) = bool_for(coder, key) {
            own_send(this, setter, &[usize::from(value)]);
        }
    }
    for (key, external_key, cells) in [
        (
            "UICollectionViewCellNibDict",
            "UICollectionViewCellPrototypeNibExternalObjects",
            true,
        ),
        (
            "UICollectionViewSupplementaryViewNibDict",
            "UICollectionViewSupplementaryViewPrototypeNibExternalObjects",
            false,
        ),
    ] {
        let nibs = object_for(coder, key).unwrap_or(0);
        let external = object_for(coder, external_key).unwrap_or(0);
        for (name, nib) in collections::dictionary_pairs(nibs) {
            let text = string::get(name);
            let registration = if cells {
                format!("UICollectionElementKindCell/{text}")
            } else {
                text
            };
            let external = collections::dictionary_get(external, name);
            runtime::send(
                this,
                "gamebridgeRegisterStoryboardPrototype:nib:externalObjects:",
                &[string::hand_out(&registration), nib, external],
            );
        }
    }
    this
}

extern "C" fn flow_init(this: Id, _: Sel, coder: Id) -> Id {
    for (key, setter) in [
        ("UIItemSize", "setItemSize:"),
        ("UIEstimatedItemSize", "setEstimatedItemSize:"),
        ("UIHeaderReferenceSize", "setHeaderReferenceSize:"),
        ("UIFooterReferenceSize", "setFooterReferenceSize:"),
    ] {
        if contains(coder, key) {
            own_send_size(this, setter, decode_size(coder, key));
        }
    }
    for (key, setter) in [
        ("UILineSpacing", "setMinimumLineSpacing:"),
        ("UIInteritemSpacing", "setMinimumInteritemSpacing:"),
    ] {
        if let Some(value) = double_for(coder, key) {
            own_send_double(this, setter, value);
        }
    }
    if let Some(value) = integer_for(coder, "UIScrollDirection") {
        own_send(this, "setScrollDirection:", &[value as usize]);
    }
    if contains(coder, "UISectionInset") {
        own_send_insets(this, "setSectionInset:", decode_insets(coder, "UISectionInset"));
    }
    this
}

extern "C" fn controller_init(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UICollectionViewController", coder);
    if let Some(value) = bool_for(coder, "UIClearsSelectionOnViewWillAppear") {
        own_send(this, "setClearsSelectionOnViewWillAppear:", &[usize::from(value)]);
    }
    this
}
