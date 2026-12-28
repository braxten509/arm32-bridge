//! What Game Kit's objects start with and how they are archived, signed in or not.
//!
//! Used by `super::register`. Uses `crate::apple::shared::{object, properties}`, `services::extras` and the
//! coder the game hands over. Games keep scores and achievements they couldn't send, to send them again later.
//!
//! What a new object holds is what a new one of Apple's holds. The names inside an archive are our own; only
//! what comes back out of one matters.
//!
//! Main parts, in order: `register`, new scores and achievements, their values, and saving and reading.

use std::sync::OnceLock;

use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{
    define_property, property_get, property_set, property_set_held, property_set_object,
};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

/// How one value lies in an archive. A careful reader is told the class of each object.
#[derive(Clone, Copy, PartialEq)]
enum Held {
    Text,
    Date,
    /// A whole number, or a floating-point number's bits.
    Whole,
}

const ACHIEVEMENT: [(&str, Held); 4] = [
    ("identifier", Held::Text),
    ("percentComplete", Held::Whole),
    ("showsCompletionBanner", Held::Whole),
    ("lastReportedDate", Held::Date),
];
const SCORE: [(&str, Held); 5] = [
    ("identifier", Held::Text),
    ("value", Held::Whole),
    ("context", Held::Whole),
    ("date", Held::Date),
    ("shouldSetDefaultLeaderboard", Held::Whole),
];

const PLAYER: [(&str, Held); 1] = [("gkGuestIdentifier", Held::Text)];
const DESCRIPTION: [(&str, Held); 8] = [
    ("identifier", Held::Text),
    ("groupIdentifier", Held::Text),
    ("title", Held::Text),
    ("achievedDescription", Held::Text),
    ("unachievedDescription", Held::Text),
    ("maximumPoints", Held::Whole),
    ("hidden", Held::Whole),
    ("replayable", Held::Whole),
];
/// What a `GKAchievement` made with plain `init` is called.
pub(super) const UNNAMED: &str = "*uninitialized achievement identifier*";

pub(super) fn register() {
    let score = runtime::class_named("GKScore");
    methods(
        score,
        &[
            ("init", new_score as usize),
            ("initWithLeaderboardIdentifier:", score_on as usize),
            ("initWithCategory:", score_on as usize),
            ("rank", rank as usize),
            ("player", stubs::return_nil as usize),
            ("playerID", stubs::return_nil as usize),
            ("formattedValue", formatted_value as usize),
            ("context", context as usize),
            ("setContext:", set_context as usize),
            ("date", date as usize),
            ("shouldSetDefaultLeaderboard", sets_default as usize),
            ("setShouldSetDefaultLeaderboard:", set_sets_default as usize),
            ("encodeWithCoder:", encode_score as usize),
            ("initWithCoder:", decode_score as usize),
        ],
    );
    let achievement = runtime::class_named("GKAchievement");
    methods(
        achievement,
        &[
            ("init", new_achievement as usize),
            ("initWithIdentifier:", achievement_named as usize),
            ("isCompleted", is_completed as usize),
            ("lastReportedDate", last_reported as usize),
            ("showsCompletionBanner", shows_banner as usize),
            ("setShowsCompletionBanner:", set_shows_banner as usize),
            ("player", stubs::return_nil as usize),
            ("playerID", gone_player_id as usize),
            ("encodeWithCoder:", encode_achievement as usize),
            ("initWithCoder:", decode_achievement as usize),
        ],
    );
    let player = runtime::class_named("GKPlayer");
    methods(
        player,
        &[
            ("isFriend", is_friend as usize),
            ("description", player_description as usize),
            ("encodeWithCoder:", encode_player as usize),
            ("initWithCoder:", decode_player as usize),
        ],
    );
    let description = runtime::class_named("GKAchievementDescription");
    methods(
        description,
        &[
            // An iPhone's description answers these, as an achievement does.
            ("percentComplete", no_percent as usize),
            ("isCompleted", is_completed as usize),
            ("lastReportedDate", last_reported as usize),
            ("encodeWithCoder:", encode_description as usize),
            ("initWithCoder:", decode_description as usize),
        ],
    );
    for class in [score, achievement, player, description] {
        class_methods(class, &[("supportsSecureCoding", yes as usize)]);
    }
}

/// Dates an object with the moment it was made.
fn date_now(this: Id, key: &'static str) {
    let now = counted::autorelease(extras::date(extras::now_since_2001()));
    property_set_object(this, key, now);
}

extern "C" fn new_score(this: Id, _: Sel) -> Id {
    date_now(this, "date");
    this
}

extern "C" fn score_on(this: Id, selector: Sel, board: Id) -> Id {
    property_set_held(this, "identifier", board);
    new_score(this, selector)
}

extern "C" fn new_achievement(this: Id, _: Sel) -> Id {
    property_set_object(this, "identifier", string::hand_out(UNNAMED));
    date_now(this, "lastReportedDate");
    this
}

extern "C" fn achievement_named(this: Id, _: Sel, identifier: Id) -> Id {
    property_set_held(this, "identifier", identifier);
    date_now(this, "lastReportedDate");
    this
}

extern "C" fn is_completed(this: Id, _: Sel) -> bool {
    property_get(this, "percentComplete").map_or(0.0, f64::from_bits) >= 100.0
}

extern "C" fn gone_player_id(_: Id, _: Sel) -> Id {
    string::hand_out(super::GONE_PLAYER_ID)
}

/// The player a bare leaderboard entry or challenge names: one with nothing in it.
pub(super) fn empty_player() -> Id {
    static EMPTY: OnceLock<Id> = OnceLock::new();
    *EMPTY.get_or_init(|| runtime::alloc_instance(runtime::class_named("GKPlayer")))
}

/// Apple marks a player with nothing in it as empty.
extern "C" fn player_description(this: Id, selector: Sel) -> Id {
    let class = runtime::lock().class_of(this);
    if class == runtime::class_named("GKPlayer") && property_get(this, "gkGuestIdentifier").is_none() {
        let name = runtime::lock().class_name(class);
        return string::hand_out(&format!("<{name}: {this:#x}> ****** EMPTY ******"));
    }
    let root = runtime::class_named("NSObject");
    let up = runtime::lock().lookup(root, selector);
    up.map_or(0, |up| {
        // SAFETY: `NSObject`'s own `description`.
        let up: extern "C" fn(Id, Sel) -> Id = unsafe { std::mem::transmute(up) };
        up(this, selector)
    })
}

define_property!(is_friend, _set_friend, "friend", bool, false);
define_property!(no_percent, _set_no_percent, "percentComplete", f64, 0.0);
define_property!(rank, _set_rank, "rank", isize, 0);
define_property!(formatted_value, _set_formatted_value, "formattedValue", copy, 0);
define_property!(last_reported, _set_last_reported, "lastReportedDate", copy, 0);
define_property!(shows_banner, set_shows_banner, "showsCompletionBanner", bool, true);
define_property!(context, set_context, "context", isize, 0);
define_property!(date, _set_date, "date", copy, 0);
define_property!(
    sets_default,
    set_sets_default,
    "shouldSetDefaultLeaderboard",
    bool,
    false
);

extern "C" fn yes(_: Id, _: Sel) -> bool {
    true
}

fn encode(this: Id, coder: Id, values: &[(&'static str, Held)]) {
    for &(key, held) in values {
        let Some(value) = property_get(this, key) else {
            continue;
        };
        let name = string::make(key);
        if held == Held::Whole {
            runtime::send(coder, "encodeInt64:forKey:", &[value as usize, name]);
        } else {
            runtime::send(coder, "encodeObject:forKey:", &[value as Id, name]);
        }
        counted::release(name);
    }
}

fn decode(this: Id, coder: Id, values: &[(&'static str, Held)]) -> Id {
    if coder == 0 {
        return this;
    }
    for &(key, held) in values {
        let name = string::make(key);
        if runtime::send(coder, "containsValueForKey:", &[name]) & 0xFF != 0 {
            if held == Held::Whole {
                let value = runtime::send(coder, "decodeInt64ForKey:", &[name]);
                property_set(this, key, value as u64);
            } else {
                let class = runtime::class_named(if held == Held::Date { "NSDate" } else { "NSString" });
                let value = runtime::send(coder, "decodeObjectOfClass:forKey:", &[class as usize, name]) as Id;
                property_set_object(this, key, value);
            }
        }
        counted::release(name);
    }
    this
}

extern "C" fn encode_score(this: Id, _: Sel, coder: Id) {
    encode(this, coder, &SCORE);
}

extern "C" fn decode_score(this: Id, _: Sel, coder: Id) -> Id {
    decode(this, coder, &SCORE)
}

extern "C" fn encode_achievement(this: Id, _: Sel, coder: Id) {
    encode(this, coder, &ACHIEVEMENT);
}

extern "C" fn decode_achievement(this: Id, _: Sel, coder: Id) -> Id {
    decode(this, coder, &ACHIEVEMENT)
}

extern "C" fn encode_player(this: Id, _: Sel, coder: Id) {
    encode(this, coder, &PLAYER);
}

extern "C" fn decode_player(this: Id, _: Sel, coder: Id) -> Id {
    decode(this, coder, &PLAYER)
}

extern "C" fn encode_description(this: Id, _: Sel, coder: Id) {
    encode(this, coder, &DESCRIPTION);
}

extern "C" fn decode_description(this: Id, _: Sel, coder: Id) -> Id {
    decode(this, coder, &DESCRIPTION)
}
