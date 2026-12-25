//! `GKRuleSystem` and `GKRule`: facts that rules find out, each held for true to some degree.
//!
//! Used by `super::register`. Uses `crate::apple::core_data` and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, rules, the system's rules and state, its facts, and running it.

use super::{allocated, array_of, handed_over, keep_list, kept, list_of, PerObject, INSTANCE_SIZE};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const PREDICATE: &str = "gkPredicate";
const FACT: &str = "gkFact";
const GRADE: &str = "gkGrade";
const ASSERTS: &str = "gkAsserts";
const RULES: &str = "gkRules";
const AGENDA: &str = "gkAgenda";
const EXECUTED: &str = "gkExecuted";
const FACTS: &str = "gkFacts";
const STATE: &str = "gkState";

/// The two blocks of a rule made from code, let go of with it.
#[derive(Default)]
struct Blocks {
    test: usize,
    action: usize,
}

static BLOCKS: PerObject<Blocks> = PerObject::new();
/// The degree of each of a system's facts, in the order of its fact list.
static GRADES: PerObject<Vec<f32>> = PerObject::new();

pub(super) fn register() {
    let rule = define_class("GKRule", "NSObject", INSTANCE_SIZE);
    class_methods(
        rule,
        &[
            ("ruleWithPredicate:assertingFact:grade:", rule_that_asserts as usize),
            ("ruleWithPredicate:retractingFact:grade:", rule_that_retracts as usize),
            ("ruleWithBlockPredicate:action:", rule_with_blocks as usize),
        ],
    );
    methods(
        rule,
        &[
            ("salience", salience as usize),
            ("setSalience:", set_salience as usize),
            ("evaluatePredicateWithSystem:", test_blocks as usize),
            ("performActionWithSystem:", act_blocks as usize),
        ],
    );
    let by_predicate = define_class("GKNSPredicateRule", "GKRule", INSTANCE_SIZE);
    methods(
        by_predicate,
        &[
            ("initWithPredicate:", init_with_predicate as usize),
            ("predicate", predicate as usize),
            ("evaluatePredicateWithSystem:", test_predicate as usize),
            ("performActionWithSystem:", act_on_fact as usize),
        ],
    );
    let system = define_class("GKRuleSystem", "NSObject", INSTANCE_SIZE);
    methods(
        system,
        &[
            ("state", state as usize),
            ("rules", rules as usize),
            ("agenda", agenda as usize),
            ("executed", executed as usize),
            ("facts", facts as usize),
            ("evaluate", evaluate as usize),
            ("reset", reset as usize),
            ("addRule:", add_rule as usize),
            ("addRulesFromArray:", add_rules as usize),
            ("removeAllRules", remove_all_rules as usize),
            ("gradeForFact:", grade_for_fact as usize),
            ("minimumGradeForFacts:", least_grade as usize),
            ("maximumGradeForFacts:", greatest_grade as usize),
            ("assertFact:", assert_fact as usize),
            ("assertFact:grade:", assert_by as usize),
            ("retractFact:", retract_fact as usize),
            ("retractFact:grade:", retract_by as usize),
        ],
    );
    runtime::on_object_finished(|object| {
        GRADES.forget(object);
        if let Some(blocks) = BLOCKS.forget(object) {
            for block in [blocks.test, blocks.action].into_iter().filter(|&block| block != 0) {
                block_release(block as *mut BlockHeader);
            }
        }
    });
}

define_property!(salience, set_salience, "gkSalience", isize, 0);

fn fact_rule(predicate: Id, fact: Id, grade: f32, asserts: bool) -> Id {
    let class = runtime::class_named("GKNSPredicateRule");
    let rule = init_with_predicate(allocated(class), 0, predicate);
    property_set_object(rule, FACT, fact);
    property_set(rule, GRADE, grade.to_bits() as u64);
    property_set(rule, ASSERTS, asserts as u64);
    handed_over(rule)
}

extern "C" fn rule_that_asserts(_: Class, _: Sel, predicate: Id, fact: Id, grade: f32) -> Id {
    fact_rule(predicate, fact, grade, true)
}

extern "C" fn rule_that_retracts(_: Class, _: Sel, predicate: Id, fact: Id, grade: f32) -> Id {
    fact_rule(predicate, fact, grade, false)
}

extern "C" fn rule_with_blocks(class: Class, _: Sel, test: usize, action: usize) -> Id {
    let rule = runtime::send(allocated(class), "init", &[]);
    let [test, action] = [test, action].map(|block| match block {
        0 => 0,
        block => block_copy(block as *mut BlockHeader) as usize,
    });
    BLOCKS.with(rule, |blocks| *blocks = Blocks { test, action });
    handed_over(rule)
}

fn blocks_of(rule: Id) -> (usize, usize) {
    BLOCKS.with(rule, |blocks| (blocks.test, blocks.action))
}

extern "C" fn test_blocks(this: Id, _: Sel, system: Id) -> bool {
    let (test, _) = blocks_of(this);
    if test == 0 {
        return false;
    }
    // SAFETY: the game's block takes the system and answers yes or no.
    let invoke: extern "C" fn(usize, Id) -> u8 = unsafe { std::mem::transmute((*(test as *const BlockHeader)).invoke) };
    invoke(test, system) != 0
}

extern "C" fn act_blocks(this: Id, _: Sel, system: Id) {
    let (_, action) = blocks_of(this);
    if action != 0 {
        // SAFETY: the game's block takes the system.
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*(action as *const BlockHeader)).invoke) };
        invoke(action, system);
    }
}

extern "C" fn init_with_predicate(this: Id, _: Sel, predicate: Id) -> Id {
    property_set_object(this, PREDICATE, predicate);
    this
}

extern "C" fn predicate(this: Id, _: Sel) -> Id {
    kept(this, PREDICATE)
}

/// The rule's predicate sees the system itself, and the system's state by `$name`.
extern "C" fn test_predicate(this: Id, _: Sel, system: Id) -> bool {
    let state = runtime::send(system, "state", &[]);
    let name = "evaluateWithObject:substitutionVariables:";
    runtime::send(kept(this, PREDICATE), name, &[system, state]) as u8 != 0
}

extern "C" fn act_on_fact(this: Id, _: Sel, system: Id) {
    let fact = kept(this, FACT);
    if fact == 0 {
        return;
    }
    let grade = f32::from_bits(property_get(this, GRADE).unwrap_or(0) as u32);
    let asserts = property_get(this, ASSERTS) == Some(1);
    change_grade(system, fact, if asserts { grade } else { -grade });
}

extern "C" fn state(this: Id, _: Sel) -> Id {
    match kept(this, STATE) {
        0 => {
            let class = runtime::class_named("NSMutableDictionary");
            let made = runtime::send(allocated(class), "init", &[]);
            property_set_object(this, STATE, made);
            counted::release(made);
            made
        }
        state => state,
    }
}

extern "C" fn rules(this: Id, _: Sel) -> Id {
    array_of(this, RULES)
}

extern "C" fn agenda(this: Id, _: Sel) -> Id {
    array_of(this, AGENDA)
}

extern "C" fn executed(this: Id, _: Sel) -> Id {
    array_of(this, EXECUTED)
}

extern "C" fn facts(this: Id, _: Sel) -> Id {
    array_of(this, FACTS)
}

fn salience_of(rule: Id) -> isize {
    runtime::send(rule, "salience", &[]) as isize
}

/// Puts rules in, the more important ones first and equal ones in the order they came.
fn add(system: Id, new: &[Id]) {
    for key in [RULES, AGENDA] {
        let mut all = list_of(system, key);
        all.extend(new.iter().copied().filter(|&rule| rule != 0));
        if key == AGENDA {
            all.sort_by_key(|&rule| std::cmp::Reverse(salience_of(rule)));
        }
        keep_list(system, key, &all);
    }
}

extern "C" fn add_rule(this: Id, _: Sel, rule: Id) {
    add(this, &[rule]);
}

extern "C" fn add_rules(this: Id, _: Sel, rules: Id) {
    add(this, &collections::array_items(rules));
}

extern "C" fn remove_all_rules(this: Id, _: Sel) {
    for key in [RULES, AGENDA, EXECUTED] {
        keep_list(this, key, &[]);
    }
}

fn is_same(first: Id, second: Id) -> bool {
    first == second || runtime::send(first, "isEqual:", &[second]) as u8 != 0
}

fn place_of(system: Id, fact: Id) -> Option<usize> {
    list_of(system, FACTS).iter().position(|&known| is_same(known, fact))
}

fn grade(system: Id, fact: Id) -> f32 {
    place_of(system, fact)
        .and_then(|place| GRADES.with(system, |grades| grades.get(place).copied()))
        .unwrap_or(0.0)
}

/// Holds a fact for truer or less true. One that is no longer true at all is dropped.
fn change_grade(system: Id, fact: Id, by: f32) {
    if fact == 0 || by.is_nan() {
        return;
    }
    let changed = (grade(system, fact) + by).clamp(0.0, 1.0);
    let mut all = list_of(system, FACTS);
    match place_of(system, fact) {
        Some(place) if changed > 0.0 => GRADES.with(system, |grades| grades[place] = changed),
        Some(place) => {
            GRADES.with(system, |grades| grades.remove(place));
            all.remove(place);
            keep_list(system, FACTS, &all);
        }
        None if changed > 0.0 => {
            all.push(fact);
            keep_list(system, FACTS, &all);
            GRADES.with(system, |grades| grades.push(changed));
        }
        None => {}
    }
}

extern "C" fn grade_for_fact(this: Id, _: Sel, fact: Id) -> f32 {
    grade(this, fact)
}

fn grades_for(system: Id, facts: Id) -> Vec<f32> {
    let asked = collections::array_items(facts);
    asked.into_iter().map(|fact| grade(system, fact)).collect()
}

/// How true it is that all these facts hold.
extern "C" fn least_grade(this: Id, _: Sel, facts: Id) -> f32 {
    grades_for(this, facts).into_iter().reduce(f32::min).unwrap_or(0.0)
}

/// How true it is that any of these facts holds.
extern "C" fn greatest_grade(this: Id, _: Sel, facts: Id) -> f32 {
    grades_for(this, facts).into_iter().reduce(f32::max).unwrap_or(0.0)
}

extern "C" fn assert_fact(this: Id, _: Sel, fact: Id) {
    change_grade(this, fact, 1.0);
}

extern "C" fn assert_by(this: Id, _: Sel, fact: Id, grade: f32) {
    change_grade(this, fact, grade);
}

extern "C" fn retract_fact(this: Id, _: Sel, fact: Id) {
    change_grade(this, fact, -1.0);
}

extern "C" fn retract_by(this: Id, _: Sel, fact: Id, grade: f32) {
    change_grade(this, fact, -grade);
}

/// Forgets the facts and lets every rule run again.
extern "C" fn reset(this: Id, _: Sel) {
    GRADES.with(this, |grades| grades.clear());
    keep_list(this, FACTS, &[]);
    keep_list(this, EXECUTED, &[]);
    let mut all = list_of(this, RULES);
    all.sort_by_key(|&rule| std::cmp::Reverse(salience_of(rule)));
    keep_list(this, AGENDA, &all);
}

/// Runs each rule that holds, once. After every one the rules left are looked at from the start again.
extern "C" fn evaluate(this: Id, _: Sel) {
    loop {
        let agenda = list_of(this, AGENDA);
        let holds = |&rule: &Id| runtime::send(rule, "evaluatePredicateWithSystem:", &[this]) as u8 != 0;
        let Some(rule) = agenda.into_iter().find(holds) else {
            return;
        };
        // Moved first: the rule may reset the system or add others.
        let mut done = list_of(this, EXECUTED);
        done.push(rule);
        keep_list(this, EXECUTED, &done);
        let mut left = list_of(this, AGENDA);
        left.retain(|&other| other != rule);
        keep_list(this, AGENDA, &left);
        runtime::send(rule, "performActionWithSystem:", &[this]);
    }
}
