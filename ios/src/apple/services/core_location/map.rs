//! Map kit's user location: `showsUserLocation`, the `MKUserLocation` and what the map's delegate hears.
//!
//! Used by `super::register_map`, after map kit has made `MKMapView`, and by `super::tracking`. Uses
//! `super::tracking` (to follow the fixes), `super::authorization` and `shared::properties`.
//!
//! Main parts, in order: `register`, showing and hiding the player, and what the delegate hears.

use std::sync::Mutex;

use super::authorization::{self, DENIED};
use super::places::Fix;
use super::{tracking, Coordinate, DENIED_ERROR};
use crate::apple::core_data::run_loop::later::later;
use crate::apple::core_data::string;
use crate::apple::screens::controls::tell;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_new};
use crate::apple_objects::runtime::{self, Id, Sel};

/// The maps that show the player.
static SHOWING: Mutex<Vec<Id>> = Mutex::new(Vec::new());

fn showing() -> Vec<Id> {
    SHOWING.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

/// Gives every new dot Apple's title, with or without a phone.
pub(super) fn register_dot() {
    let dot = runtime::class_named("MKUserLocation");
    if dot != 0 {
        methods(dot, &[("init", titled as usize)]);
    }
}

extern "C" fn titled(this: Id, _: Sel) -> Id {
    property_set_new(this, "title", string::make("My Location"));
    this
}

/// Adds the methods to the map view and its dot.
pub(super) fn register() {
    let map = runtime::class_named("MKMapView");
    if map == 0 {
        return;
    }
    methods(
        map,
        &[
            ("showsUserLocation", shows as usize),
            ("setShowsUserLocation:", set_shows as usize),
            ("userLocation", user_location as usize),
            ("isUserLocationVisible", visible as usize),
        ],
    );
    let dot = runtime::class_named("MKUserLocation");
    if dot != 0 {
        methods(dot, &[("coordinate", coordinate as usize)]);
    }
}

extern "C" fn shows(this: Id, _: Sel) -> bool {
    showing().contains(&this)
}

extern "C" fn set_shows(this: Id, _: Sel, shown: bool) {
    if shows(this, 0) == shown {
        return;
    }
    if shown {
        counted::keep(this);
        SHOWING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(this);
        told(this, "mapViewWillStartLocatingUser:", &[this]);
        if authorization::status() == DENIED {
            fail(this);
        }
        tracking::follow(this, tracking::BALANCED, came);
    } else {
        SHOWING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|&map| map != this);
        tracking::unfollow(this);
        told(this, "mapViewDidStopLocatingUser:", &[this]);
        counted::release(this);
    }
}

extern "C" fn user_location(this: Id, _: Sel) -> Id {
    let kept = property_get(this, "userLocation").unwrap_or(0) as Id;
    if kept != 0 {
        return kept;
    }
    let dot = runtime::send(runtime::class_named("MKUserLocation"), "alloc", &[]);
    let dot = runtime::send(dot, "init", &[]);
    property_set_new(this, "userLocation", dot);
    dot
}

extern "C" fn visible(this: Id, _: Sel) -> bool {
    shows(this, 0) && authorization::allowed() && tracking::latest().is_some()
}

extern "C" fn coordinate(this: Id, _: Sel) -> Coordinate {
    let number = |key: &'static str, unset: f64| property_get(this, key).map_or(unset, f64::from_bits);
    // Nowhere until the first fix.
    Coordinate {
        latitude: number("latitude", -180.0),
        longitude: number("longitude", -180.0),
    }
}

/// Tells the map's delegate on the main thread.
fn told(map: Id, message: &'static str, arguments: &[Id]) {
    let arguments = arguments.to_vec();
    arguments.iter().for_each(|&object| counted::keep(object));
    later(move || {
        let delegate = runtime::send(map, "delegate", &[]);
        tell(delegate, message, &arguments);
        arguments.into_iter().for_each(counted::release);
    });
}

fn fail(map: Id) {
    counted::keep(map);
    later(move || {
        let delegate = runtime::send(map, "delegate", &[]);
        let error = super::error(DENIED_ERROR);
        tell(delegate, "mapView:didFailToLocateUserWithError:", &[map, error]);
        counted::release(map);
    });
}

fn came(map: Id, fix: &Fix) {
    let fix = *fix;
    counted::keep(map);
    later(move || {
        // Turned off or forbidden meanwhile: the map hears nothing.
        if !shows(map, 0) || !authorization::allowed() {
            return counted::release(map);
        }
        let dot = user_location(map, 0);
        property_set(dot, "latitude", fix.at.latitude.to_bits());
        property_set(dot, "longitude", fix.at.longitude.to_bits());
        property_set_new(dot, "location", super::places::location(&fix));
        let delegate = runtime::send(map, "delegate", &[]);
        tell(delegate, "mapView:didUpdateUserLocation:", &[map, dot]);
        counted::release(map);
    });
}

/// Refused while a map shows the player: its delegate hears it.
pub(super) fn authorization_changed() {
    for map in showing() {
        if authorization::status() == DENIED {
            fail(map);
        }
    }
}
