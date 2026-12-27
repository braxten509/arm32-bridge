//! `SKRange`, `SKConstraint`, and `SKRegion` geometry and constraint definitions.
//!
//! Used by `sprite_kit::register` and `scene` (applying constraints each frame) to clamp node
//! positions, distances, and orientations, and to perform set operations on 2D regions.
//!
//! Uses `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `RangeState`, `ConstraintKind`, `ConstraintState`, and `RegionShape`
//! types, global storage tables, `cleanup_constraints`/`constraint_state`/`register`, and methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::OBJECT_INSTANCE_SIZE;
use crate::apple::core_data::string;
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::shared::game_objects::note_named;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Numeric bounds used by `SKRange` and `SKConstraint`.
#[derive(Clone, Copy)]
pub(super) struct RangeState {
    pub(super) lower: f64,
    pub(super) upper: f64,
}

impl Default for RangeState {
    fn default() -> Self {
        Self {
            lower: f64::MIN,
            upper: f64::MAX,
        }
    }
}

/// Kind of constraint stored on an `SKConstraint`.
#[derive(Clone)]
pub(super) enum ConstraintKind {
    PositionX(RangeState),
    PositionY(RangeState),
    PositionXY(RangeState, RangeState),
    DistanceToNode(RangeState, Id),
    DistanceToPoint(RangeState, Point, Id),
    RotationZ(RangeState),
    OrientToNode(Id, RangeState),
    OrientToPoint(Point, Id, RangeState),
}

/// Stored state for `SKConstraint`.
#[derive(Clone)]
pub(super) struct ConstraintState {
    pub(super) kind: ConstraintKind,
    pub(super) enabled: bool,
    pub(super) reference_node: Id,
}

/// Stored geometric region for `SKRegion`.
#[derive(Clone)]
enum RegionShape {
    Empty,
    Infinite,
    Circle(f64),
    Rectangle(Size),
    Path(Id),
    Inverse(Box<RegionShape>),
    Union(Box<RegionShape>, Box<RegionShape>),
    Difference(Box<RegionShape>, Box<RegionShape>),
    Intersection(Box<RegionShape>, Box<RegionShape>),
}

impl RegionShape {
    fn contains(&self, point: Point) -> bool {
        match self {
            RegionShape::Empty => false,
            RegionShape::Infinite => true,
            RegionShape::Circle(radius) => point.x * point.x + point.y * point.y <= radius * radius,
            RegionShape::Rectangle(size) => point.x.abs() <= size.width * 0.5 && point.y.abs() <= size.height * 0.5,
            RegionShape::Path(path) => *path != 0 && drawing::path_contains(*path, point, false),
            RegionShape::Inverse(inner) => !inner.contains(point),
            RegionShape::Union(first, second) => first.contains(point) || second.contains(point),
            RegionShape::Difference(first, second) => first.contains(point) && !second.contains(point),
            RegionShape::Intersection(first, second) => first.contains(point) && second.contains(point),
        }
    }
}

static RANGES: Mutex<Option<HashMap<Id, RangeState>>> = Mutex::new(None);
static CONSTRAINTS: Mutex<Option<HashMap<Id, ConstraintState>>> = Mutex::new(None);
static REGIONS: Mutex<Option<HashMap<Id, RegionShape>>> = Mutex::new(None);

/// Removes `object` from range, constraint, and region tables on deallocation.
pub(super) fn cleanup_constraints(object: Id) {
    if let Some(map) = RANGES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        map.remove(&object);
    }
    if let Some(map) = CONSTRAINTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        map.remove(&object);
    }
    if let Some(map) = REGIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        map.remove(&object);
    }
}

/// Returns the `ConstraintState` for `constraint`, if valid.
pub(super) fn constraint_state(constraint: Id) -> Option<ConstraintState> {
    CONSTRAINTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&constraint).cloned())
}

/// Registers `SKRange`, `SKConstraint`, and `SKRegion`.
pub(super) fn register() {
    let range_class = define_class("SKRange", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        range_class,
        &[
            ("rangeWithLowerLimit:upperLimit:", range_lower_upper as usize),
            ("rangeWithConstantValue:", range_constant as usize),
            ("rangeWithValue:variance:", range_value_variance as usize),
            ("rangeWithLowerLimit:", range_lower_only as usize),
            ("rangeWithUpperLimit:", range_upper_only as usize),
            ("rangeWithNoLimits", range_no_limits as usize),
        ],
    );
    methods(
        range_class,
        &[
            ("lowerLimit", range_get_lower as usize),
            ("setLowerLimit:", range_set_lower as usize),
            ("upperLimit", range_get_upper as usize),
            ("setUpperLimit:", range_set_upper as usize),
            ("description", range_description as usize),
        ],
    );

    let constraint_class = define_class("SKConstraint", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        constraint_class,
        &[
            ("positionX:", constraint_position_x as usize),
            ("positionY:", constraint_position_y as usize),
            ("positionX:Y:", constraint_position_xy as usize),
            ("distance:toNode:", constraint_distance_node as usize),
            ("distance:toPoint:", constraint_distance_point as usize),
            ("distance:toPoint:inNode:", constraint_distance_point_in_node as usize),
            ("zRotation:", constraint_z_rotation as usize),
            ("orientToNode:offset:", constraint_orient_node as usize),
            ("orientToPoint:offset:", constraint_orient_point as usize),
            ("orientToPoint:inNode:offset:", constraint_orient_point_in_node as usize),
        ],
    );
    methods(
        constraint_class,
        &[
            ("enabled", constraint_enabled as usize),
            ("setEnabled:", constraint_set_enabled as usize),
            ("referenceNode", constraint_reference_node as usize),
            ("setReferenceNode:", constraint_set_reference_node as usize),
        ],
    );

    let region_class = define_class("SKRegion", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(region_class, &[("infiniteRegion", region_infinite as usize)]);
    methods(
        region_class,
        &[
            ("initWithRadius:", region_init_radius as usize),
            ("initWithSize:", region_init_size as usize),
            ("initWithPath:", region_init_path as usize),
            ("containsPoint:", region_contains_point as usize),
            ("inverseRegion", region_inverse as usize),
            ("regionByUnionWithRegion:", region_union as usize),
            ("regionByDifferenceFromRegion:", region_difference as usize),
            ("regionByIntersectionWithRegion:", region_intersection as usize),
        ],
    );
}

fn make_range(lower: f64, upper: f64) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("SKRange"));
    RANGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(instance, RangeState { lower, upper });
    instance
}

fn read_range(range: Id) -> RangeState {
    RANGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&range).copied())
        .unwrap_or_default()
}

extern "C" fn range_lower_upper(_class: Class, _selector: Sel, lower: f64, upper: f64) -> Id {
    make_range(lower, upper)
}

extern "C" fn range_constant(_class: Class, _selector: Sel, value: f64) -> Id {
    make_range(value, value)
}

extern "C" fn range_value_variance(_class: Class, _selector: Sel, value: f64, variance: f64) -> Id {
    let spread = variance.abs();
    make_range(value - spread, value + spread)
}

extern "C" fn range_lower_only(_class: Class, _selector: Sel, lower: f64) -> Id {
    make_range(lower, f64::MAX)
}

extern "C" fn range_upper_only(_class: Class, _selector: Sel, upper: f64) -> Id {
    make_range(f64::MIN, upper)
}

extern "C" fn range_no_limits(_class: Class, _selector: Sel) -> Id {
    make_range(f64::MIN, f64::MAX)
}

extern "C" fn range_get_lower(this: Id, _selector: Sel) -> f64 {
    read_range(this).lower
}

extern "C" fn range_set_lower(this: Id, _selector: Sel, lower: f64) {
    RANGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .lower = lower;
}

extern "C" fn range_get_upper(this: Id, _selector: Sel) -> f64 {
    read_range(this).upper
}

extern "C" fn range_set_upper(this: Id, _selector: Sel, upper: f64) {
    RANGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .upper = upper;
}

extern "C" fn range_description(this: Id, _selector: Sel) -> Id {
    let range = read_range(this);
    string::hand_out(&format!(
        "<SKRange> lowerLimit:{:.2} upperLimit:{:.2}",
        range.lower, range.upper
    ))
}

fn make_constraint(kind: ConstraintKind) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("SKConstraint"));
    CONSTRAINTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            instance,
            ConstraintState {
                kind,
                enabled: true,
                reference_node: 0,
            },
        );
    instance
}

extern "C" fn constraint_position_x(_class: Class, _selector: Sel, range: Id) -> Id {
    make_constraint(ConstraintKind::PositionX(read_range(range)))
}

extern "C" fn constraint_position_y(_class: Class, _selector: Sel, range: Id) -> Id {
    make_constraint(ConstraintKind::PositionY(read_range(range)))
}

extern "C" fn constraint_position_xy(_class: Class, _selector: Sel, range_x: Id, range_y: Id) -> Id {
    make_constraint(ConstraintKind::PositionXY(read_range(range_x), read_range(range_y)))
}

extern "C" fn constraint_distance_node(_class: Class, _selector: Sel, range: Id, target: Id) -> Id {
    make_constraint(ConstraintKind::DistanceToNode(read_range(range), target))
}

extern "C" fn constraint_distance_point(_class: Class, _selector: Sel, range: Id, point: Point) -> Id {
    make_constraint(ConstraintKind::DistanceToPoint(read_range(range), point, 0))
}

extern "C" fn constraint_distance_point_in_node(
    _class: Class,
    _selector: Sel,
    range: Id,
    point: Point,
    node: Id,
) -> Id {
    make_constraint(ConstraintKind::DistanceToPoint(read_range(range), point, node))
}

extern "C" fn constraint_z_rotation(_class: Class, _selector: Sel, range: Id) -> Id {
    make_constraint(ConstraintKind::RotationZ(read_range(range)))
}

extern "C" fn constraint_orient_node(_class: Class, _selector: Sel, target: Id, offset: Id) -> Id {
    make_constraint(ConstraintKind::OrientToNode(target, read_range(offset)))
}

extern "C" fn constraint_orient_point(_class: Class, _selector: Sel, point: Point, offset: Id) -> Id {
    make_constraint(ConstraintKind::OrientToPoint(point, 0, read_range(offset)))
}

extern "C" fn constraint_orient_point_in_node(_class: Class, _selector: Sel, point: Point, node: Id, offset: Id) -> Id {
    make_constraint(ConstraintKind::OrientToPoint(point, node, read_range(offset)))
}

extern "C" fn constraint_enabled(this: Id, _selector: Sel) -> bool {
    constraint_state(this).is_some_and(|state| state.enabled)
}

extern "C" fn constraint_set_enabled(this: Id, _selector: Sel, enabled: u8) {
    if let Some(state) = CONSTRAINTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.get_mut(&this))
    {
        state.enabled = enabled != 0;
    }
}

extern "C" fn constraint_reference_node(this: Id, _selector: Sel) -> Id {
    constraint_state(this).map_or(0, |state| state.reference_node)
}

extern "C" fn constraint_set_reference_node(this: Id, _selector: Sel, node: Id) {
    note_named(node);
    if let Some(state) = CONSTRAINTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.get_mut(&this))
    {
        state.reference_node = node;
    }
}

fn store_region(region: Id, shape: RegionShape) -> Id {
    REGIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(region, shape);
    region
}

fn read_region(region: Id) -> RegionShape {
    REGIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&region).cloned())
        .unwrap_or(RegionShape::Empty)
}

extern "C" fn region_infinite(class: Class, _selector: Sel) -> Id {
    store_region(runtime::alloc_instance(class), RegionShape::Infinite)
}

extern "C" fn region_init_radius(this: Id, _selector: Sel, radius: f32) -> Id {
    store_region(this, RegionShape::Circle(radius.abs() as f64))
}

extern "C" fn region_init_size(this: Id, _selector: Sel, size: Size) -> Id {
    store_region(this, RegionShape::Rectangle(size))
}

extern "C" fn region_init_path(this: Id, _selector: Sel, path: Id) -> Id {
    let copied = if path != 0 { drawing::path_copy(path) } else { 0 };
    store_region(this, RegionShape::Path(copied))
}

/// Whether `point` (from the region's middle) is in it.
pub(super) fn region_holds(region: Id, point: Point) -> bool {
    read_region(region).contains(point)
}

extern "C" fn region_contains_point(this: Id, _selector: Sel, point: Point) -> bool {
    read_region(this).contains(point)
}

extern "C" fn region_inverse(this: Id, _selector: Sel) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("SKRegion"));
    store_region(instance, RegionShape::Inverse(Box::new(read_region(this))))
}

extern "C" fn region_union(this: Id, _selector: Sel, other: Id) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("SKRegion"));
    store_region(
        instance,
        RegionShape::Union(Box::new(read_region(this)), Box::new(read_region(other))),
    )
}

extern "C" fn region_difference(this: Id, _selector: Sel, other: Id) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("SKRegion"));
    store_region(
        instance,
        RegionShape::Difference(Box::new(read_region(this)), Box::new(read_region(other))),
    )
}

extern "C" fn region_intersection(this: Id, _selector: Sel, other: Id) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("SKRegion"));
    store_region(
        instance,
        RegionShape::Intersection(Box::new(read_region(this)), Box::new(read_region(other))),
    )
}
