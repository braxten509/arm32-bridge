//! `GKGoal`, `GKBehavior` and `GKCompositeBehavior`: what an agent wants, and how much.
//!
//! Used by `super::register` and `super::agents`. Uses `super::steering`, `super::paths`,
//! `super::obstacles` and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, making goals, behaviors and their weights, and the push all of it
//! gives an agent.

use super::obstacles::hindrance_of;
use super::paths::line_of;
use super::random_numbers::Generator;
use super::steering::{length, minus, plus, times, Agent, Place, AGENTS, ORIGIN};
use super::{
    allocated, array_of, handed_over, is_kind, keep_list, kept, list_of, make_plain, PerObject, INSTANCE_SIZE,
};
use crate::apple::core_data::collections;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use rustc_hash::FxHashMap;

/// The other agents or the obstacles a goal is about.
const OTHERS: &str = "gkOthers";
const PATH: &str = "gkPath";
/// The goals of a behavior, or the behaviors of a composite one.
const PARTS: &str = "gkParts";
/// The furthest a wandering agent's lean changes in one step.
const LEAN_STEP: f32 = 0.2;

#[derive(Clone, Copy, Default)]
enum Wish {
    #[default]
    Nothing,
    Seek,
    Flee,
    AvoidObstacles(f32),
    AvoidAgents(f32),
    Separate(f32, f32),
    Align(f32, f32),
    Cohere(f32, f32),
    ReachSpeed(f32),
    /// The speed, and how far it leans to each side now.
    Wander(f32, [f32; 2]),
    Intercept(f32),
    FollowPath(f32, bool),
    StayOnPath(f32),
}

static WISHES: PerObject<Wish> = PerObject::new();
static WEIGHTS: PerObject<FxHashMap<Id, f32>> = PerObject::new();

pub(super) fn register() {
    let goal = define_class("GKGoal", "NSObject", INSTANCE_SIZE);
    class_methods(
        goal,
        &[
            ("goalToSeekAgent:", seek as usize),
            ("goalToFleeAgent:", flee as usize),
            ("goalToAvoidObstacles:maxPredictionTime:", avoid_obstacles as usize),
            ("goalToAvoidAgents:maxPredictionTime:", avoid_agents as usize),
            ("goalToSeparateFromAgents:maxDistance:maxAngle:", separate as usize),
            ("goalToAlignWithAgents:maxDistance:maxAngle:", align as usize),
            ("goalToCohereWithAgents:maxDistance:maxAngle:", cohere as usize),
            ("goalToReachTargetSpeed:", reach_speed as usize),
            ("goalToWander:", wander as usize),
            ("goalToInterceptAgent:maxPredictionTime:", intercept as usize),
            ("goalToFollowPath:maxPredictionTime:forward:", follow_path as usize),
            ("goalToStayOnPath:maxPredictionTime:", stay_on_path as usize),
        ],
    );
    methods(goal, &[("copyWithZone:", copy_goal as usize)]);
    let behavior = define_class("GKBehavior", "NSObject", INSTANCE_SIZE);
    class_methods(
        behavior,
        &[
            ("behavior", make_plain as usize),
            ("behaviorWithGoal:weight:", with_one as usize),
            ("behaviorWithGoals:", with_many as usize),
            ("behaviorWithGoals:andWeights:", with_weights as usize),
            ("behaviorWithWeightedGoals:", with_weighted as usize),
        ],
    );
    methods(
        behavior,
        &[
            ("goalCount", count as usize),
            ("setWeight:forGoal:", set_weight as usize),
            ("weightForGoal:", weight as usize),
            ("removeGoal:", remove as usize),
            ("removeAllGoals", remove_all as usize),
        ],
    );
    let composite = define_class("GKCompositeBehavior", "GKBehavior", INSTANCE_SIZE);
    class_methods(
        composite,
        &[
            ("behaviorWithBehaviors:", with_many as usize),
            ("behaviorWithBehaviors:andWeights:", with_weights as usize),
        ],
    );
    methods(
        composite,
        &[
            ("behaviorCount", count as usize),
            ("setWeight:forBehavior:", set_weight as usize),
            ("weightForBehavior:", weight as usize),
            ("removeBehavior:", remove as usize),
            ("removeAllBehaviors", remove_all as usize),
        ],
    );
    methods(
        behavior,
        &[
            ("copyWithZone:", copy_behavior as usize),
            ("objectAtIndexedSubscript:", part_at as usize),
            ("setObject:forKeyedSubscript:", set_weight_number as usize),
            ("objectForKeyedSubscript:", weight_number as usize),
            ("countByEnumeratingWithState:objects:count:", enumerate as usize),
        ],
    );
    runtime::on_object_finished(|object| {
        WISHES.forget(object);
        WEIGHTS.forget(object);
    });
}

fn goal(class: Class, wish: Wish, others: &[Id], path: Id) -> Id {
    let made = runtime::send(allocated(class), "init", &[]);
    WISHES.with(made, |kept| *kept = wish);
    keep_list(made, OTHERS, others);
    property_set_object(made, PATH, path);
    handed_over(made)
}

fn about(class: Class, wish: Wish, others: Id) -> Id {
    goal(class, wish, &collections::array_items(others), 0)
}

extern "C" fn seek(class: Class, _: Sel, other: Id) -> Id {
    goal(class, Wish::Seek, &[other], 0)
}

extern "C" fn flee(class: Class, _: Sel, other: Id) -> Id {
    goal(class, Wish::Flee, &[other], 0)
}

extern "C" fn avoid_obstacles(class: Class, _: Sel, obstacles: Id, seconds: f64) -> Id {
    about(class, Wish::AvoidObstacles(seconds as f32), obstacles)
}

extern "C" fn avoid_agents(class: Class, _: Sel, agents: Id, seconds: f64) -> Id {
    about(class, Wish::AvoidAgents(seconds as f32), agents)
}

extern "C" fn separate(class: Class, _: Sel, agents: Id, distance: f32, angle: f32) -> Id {
    about(class, Wish::Separate(distance, angle), agents)
}

extern "C" fn align(class: Class, _: Sel, agents: Id, distance: f32, angle: f32) -> Id {
    about(class, Wish::Align(distance, angle), agents)
}

extern "C" fn cohere(class: Class, _: Sel, agents: Id, distance: f32, angle: f32) -> Id {
    about(class, Wish::Cohere(distance, angle), agents)
}

extern "C" fn reach_speed(class: Class, _: Sel, speed: f32) -> Id {
    goal(class, Wish::ReachSpeed(speed), &[], 0)
}

extern "C" fn wander(class: Class, _: Sel, speed: f32) -> Id {
    goal(class, Wish::Wander(speed, [0.0; 2]), &[], 0)
}

extern "C" fn intercept(class: Class, _: Sel, other: Id, seconds: f64) -> Id {
    goal(class, Wish::Intercept(seconds as f32), &[other], 0)
}

extern "C" fn follow_path(class: Class, _: Sel, path: Id, seconds: f64, forward: u8) -> Id {
    goal(class, Wish::FollowPath(seconds as f32, forward != 0), &[], path)
}

extern "C" fn stay_on_path(class: Class, _: Sel, path: Id, seconds: f64) -> Id {
    goal(class, Wish::StayOnPath(seconds as f32), &[], path)
}

extern "C" fn copy_goal(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let wish = WISHES.with(this, |wish| *wish);
    let copied = goal(class, wish, &list_of(this, OTHERS), kept(this, PATH));
    runtime::send(copied, "retain", &[])
}

fn empty_behavior(class: Class) -> Id {
    handed_over(runtime::send(allocated(class), "init", &[]))
}

extern "C" fn with_one(class: Class, _: Sel, part: Id, weight: f32) -> Id {
    let made = empty_behavior(class);
    weigh(made, part, weight);
    made
}

extern "C" fn with_many(class: Class, _: Sel, parts: Id) -> Id {
    let made = empty_behavior(class);
    for part in collections::array_items(parts) {
        weigh(made, part, 1.0);
    }
    made
}

extern "C" fn with_weights(class: Class, _: Sel, parts: Id, weights: Id) -> Id {
    let made = empty_behavior(class);
    let weights = collections::array_items(weights);
    for (index, part) in collections::array_items(parts).into_iter().enumerate() {
        let weight = weights
            .get(index)
            .map_or(1.0, |&number| collections::number_as_f64(number));
        weigh(made, part, weight as f32);
    }
    made
}

extern "C" fn with_weighted(class: Class, _: Sel, weighted: Id) -> Id {
    let made = empty_behavior(class);
    for (part, number) in collections::dictionary_pairs(weighted) {
        weigh(made, part, collections::number_as_f64(number) as f32);
    }
    made
}

/// Puts `part` in with this weight, or changes the weight of one that is in.
fn weigh(behavior: Id, part: Id, weight: f32) {
    if part == 0 {
        return;
    }
    let mut all = list_of(behavior, PARTS);
    if !all.contains(&part) {
        all.push(part);
        keep_list(behavior, PARTS, &all);
    }
    WEIGHTS.with(behavior, |weights| weights.insert(part, weight));
}

fn weight_of(behavior: Id, part: Id) -> Option<f32> {
    WEIGHTS.with(behavior, |weights| weights.get(&part).copied())
}

extern "C" fn count(this: Id, _: Sel) -> isize {
    list_of(this, PARTS).len() as isize
}

extern "C" fn set_weight(this: Id, _: Sel, weight: f32, part: Id) {
    weigh(this, part, weight);
}

extern "C" fn weight(this: Id, _: Sel, part: Id) -> f32 {
    weight_of(this, part).unwrap_or(0.0)
}

extern "C" fn remove(this: Id, _: Sel, part: Id) {
    WEIGHTS.with(this, |weights| weights.remove(&part));
    let mut all = list_of(this, PARTS);
    all.retain(|&other| other != part);
    keep_list(this, PARTS, &all);
}

extern "C" fn remove_all(this: Id, _: Sel) {
    WEIGHTS.with(this, |weights| weights.clear());
    keep_list(this, PARTS, &[]);
}

extern "C" fn copy_behavior(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let copied = runtime::send(allocated(class), "init", &[]);
    for part in list_of(this, PARTS) {
        weigh(copied, part, weight_of(this, part).unwrap_or(0.0));
    }
    copied
}

extern "C" fn part_at(this: Id, _: Sel, index: usize) -> Id {
    list_of(this, PARTS).get(index).copied().unwrap_or(0)
}

extern "C" fn set_weight_number(this: Id, selector: Sel, number: Id, part: Id) {
    if number == 0 {
        remove(this, selector, part);
    } else {
        weigh(this, part, collections::number_as_f64(number) as f32);
    }
}

extern "C" fn weight_number(this: Id, _: Sel, part: Id) -> Id {
    weight_of(this, part).map_or(0, |weight| handed_over(collections::number_float(weight as f64)))
}

extern "C" fn enumerate(this: Id, _: Sel, state: usize, buffer: usize, room: usize) -> usize {
    let name = "countByEnumeratingWithState:objects:count:";
    runtime::send(array_of(this, PARTS), name, &[state, buffer, room])
}

/// The push `behavior` (either kind) gives `agent`, whose object is `this`.
pub(super) fn push_of(behavior: Id, this: Id, agent: &Agent) -> Place {
    let composite = is_kind(behavior, "GKCompositeBehavior");
    let pushes = list_of(behavior, PARTS).into_iter().map(|part| {
        let push = if composite {
            push_of(part, this, agent)
        } else {
            push_of_goal(part, this, agent)
        };
        times(push, weight_of(behavior, part).unwrap_or(0.0))
    });
    pushes.fold(ORIGIN, plus)
}

fn push_of_goal(goal: Id, this: Id, agent: &Agent) -> Place {
    let others = || -> Vec<Agent> {
        list_of(goal, OTHERS)
            .into_iter()
            .filter(|&other| other != this && other != 0)
            .map(|other| AGENTS.with(other, |state| *state))
            .collect()
    };
    let toward = |work: &dyn Fn(&Agent) -> Place| others().first().map_or(ORIGIN, work);
    let line = || line_of(kept(goal, PATH));
    match WISHES.with(goal, |wish| *wish) {
        Wish::Nothing => ORIGIN,
        Wish::Seek => toward(&|other| agent.seek(other.position)),
        Wish::Flee => toward(&|other| agent.flee(other.position)),
        Wish::Intercept(seconds) => toward(&|other| agent.intercept(other, seconds)),
        Wish::AvoidObstacles(seconds) => {
            let things: Vec<_> = list_of(goal, OTHERS).into_iter().filter_map(hindrance_of).collect();
            agent.avoid(&things, seconds)
        }
        Wish::AvoidAgents(seconds) => agent.avoid_agents(&others(), seconds),
        Wish::Separate(reach, angle) => agent.separate(&others(), reach, angle),
        Wish::Align(reach, angle) => agent.align(&others(), reach, angle),
        Wish::Cohere(reach, angle) => agent.cohere(&others(), reach, angle),
        Wish::ReachSpeed(speed) => agent.reach_speed(speed),
        Wish::Wander(speed, lean) => {
            let mut random = Generator::System;
            let lean = lean.map(|side| {
                let step = (random.uniform() * 2.0 - 1.0) * LEAN_STEP;
                (side + step).clamp(-1.0, 1.0)
            });
            WISHES.with(goal, |wish| *wish = Wish::Wander(speed, lean));
            agent.wander(speed, lean)
        }
        Wish::FollowPath(seconds, forward) => {
            let ahead = agent.ahead(seconds);
            let reach = length(minus(ahead, agent.position)).max(agent.most_speed * seconds);
            line()
                .way_along(agent.position, ahead, reach, forward)
                .map_or(ORIGIN, |target| agent.seek(target))
        }
        Wish::StayOnPath(seconds) => line()
            .way_back(agent.ahead(seconds))
            .map_or(ORIGIN, |target| agent.seek(target)),
    }
}
