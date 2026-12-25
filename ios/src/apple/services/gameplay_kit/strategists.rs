//! `GKMinmaxStrategist` and `GKMonteCarloStrategist`: the best move in a game with turns.
//!
//! Used by `super::register`. Uses `super::random_numbers` and the game's own model by message.
//!
//! Main parts, in order: `register`, asking the game's model, looking ahead (with moves cut off that
//! can't matter), choosing among the best, and playing on by chance.

use super::random_numbers::Generator;
use super::{handed_over, kept, INSTANCE_SIZE};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get};
use crate::apple_objects::runtime::{self, Id, Sel};

const MODEL: &str = "gkGameModel";
const RANDOM: &str = "gkRandomSource";
/// Apple's `GKGameModelMaxScore`: a move that wins.
const BEST_SCORE: isize = 1 << 24;
/// Moves after which a game played by chance counts as even.
const LONGEST_PLAY: usize = 500;

pub(super) fn register() {
    let shared: [(&str, usize); 4] = [
        ("gameModel", game_model as usize),
        ("setGameModel:", set_game_model as usize),
        ("randomSource", random_source as usize),
        ("setRandomSource:", set_random_source as usize),
    ];
    let looking = define_class("GKMinmaxStrategist", "NSObject", INSTANCE_SIZE);
    methods(looking, &shared);
    methods(
        looking,
        &[
            ("maxLookAheadDepth", depth as usize),
            ("setMaxLookAheadDepth:", set_depth as usize),
            ("bestMoveForPlayer:", best_for_player as usize),
            ("bestMoveForActivePlayer", best_for_active as usize),
            ("randomMoveForPlayer:fromNumberOfBestMoves:", random_of_best as usize),
        ],
    );
    let playing = define_class("GKMonteCarloStrategist", "NSObject", INSTANCE_SIZE);
    methods(playing, &shared);
    methods(
        playing,
        &[
            ("budget", budget as usize),
            ("setBudget:", set_budget as usize),
            ("explorationParameter", exploration as usize),
            ("setExplorationParameter:", set_exploration as usize),
            ("bestMoveForActivePlayer", played_best as usize),
        ],
    );
}

define_property!(game_model, set_game_model, "gkGameModel", id, 0);
define_property!(random_source, set_random_source, "gkRandomSource", id, 0);
define_property!(depth, set_depth, "gkDepth", isize, 0);
define_property!(budget, set_budget, "gkBudget", isize, 0);
define_property!(exploration, set_exploration, "gkExploration", isize, 1);

/// What of the optional calls the game's model has.
#[derive(Clone, Copy)]
struct Model {
    scores: bool,
    wins: bool,
    losses: bool,
    takes_back: bool,
}

impl Model {
    fn new(model: Id) -> Self {
        let has = |name| runtime::responds(model, name);
        Model {
            scores: has("scoreForPlayer:"),
            wins: has("isWinForPlayer:"),
            losses: has("isLossForPlayer:"),
            takes_back: has("unapplyGameModelUpdate:"),
        }
    }

    fn has_won(&self, model: Id, player: Id) -> bool {
        self.wins && runtime::send(model, "isWinForPlayer:", &[player]) as u8 != 0
    }

    fn has_lost(&self, model: Id, player: Id) -> bool {
        self.losses && runtime::send(model, "isLossForPlayer:", &[player]) as u8 != 0
    }

    fn score(&self, model: Id, player: Id) -> isize {
        if self.scores {
            runtime::send(model, "scoreForPlayer:", &[player]) as isize
        } else {
            0
        }
    }
}

fn active_player(model: Id) -> Id {
    runtime::send(model, "activePlayer", &[])
}

/// Whether both stand for one player: a copied board may have players of its own.
fn same_player(one: Id, other: Id) -> bool {
    if one == other {
        return true;
    }
    if one == 0 || other == 0 {
        return false;
    }
    if runtime::responds(one, "playerId") && runtime::responds(other, "playerId") {
        return runtime::send(one, "playerId", &[]) == runtime::send(other, "playerId", &[]);
    }
    runtime::send(one, "isEqual:", &[other]) as u8 != 0
}

/// The moves `player` can make now.
fn moves_for(model: Id, player: Id) -> Vec<Id> {
    match runtime::send(model, "gameModelUpdatesForPlayer:", &[player]) {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

/// Lets go of what the game's model hands out while it is asked thousands of times.
fn with_pool<Answer>(work: impl FnOnce() -> Answer) -> Answer {
    let token = counted::pool_push();
    let answer = work();
    counted::pool_pop(token);
    answer
}

struct LookAhead {
    model: Model,
    player: Id,
}

impl LookAhead {
    /// What the position is worth to the player when the next `left` moves are played well.
    ///
    /// `least` and `most` are what the two sides can get elsewhere: a move outside them is not looked into.
    fn worth(&self, model: Id, left: isize, mut least: isize, mut most: isize) -> isize {
        // A win soon is better than one later.
        if self.model.has_won(model, self.player) {
            return BEST_SCORE + left;
        }
        if self.model.has_lost(model, self.player) {
            return -BEST_SCORE - left;
        }
        if left <= 0 {
            return self.model.score(model, self.player);
        }
        let mover = active_player(model);
        let moves = moves_for(model, mover);
        if moves.is_empty() {
            return self.model.score(model, self.player);
        }
        let own_move = same_player(mover, self.player);
        let mut best = if own_move { isize::MIN } else { isize::MAX };
        for step in moves {
            let worth = self.after(model, step, |next| self.worth(next, left - 1, least, most));
            if own_move {
                best = best.max(worth);
                least = least.max(best);
            } else {
                best = best.min(worth);
                most = most.min(best);
            }
            if least >= most {
                break;
            }
        }
        best
    }

    /// Asks `work` about the position after `step`, and leaves `model` as it was.
    fn after(&self, model: Id, step: Id, work: impl FnOnce(Id) -> isize) -> isize {
        with_pool(|| {
            if self.model.takes_back {
                runtime::send(model, "applyGameModelUpdate:", &[step]);
                let answer = work(model);
                runtime::send(model, "unapplyGameModelUpdate:", &[step]);
                return answer;
            }
            let next = runtime::send(model, "copy", &[]);
            runtime::send(next, "applyGameModelUpdate:", &[step]);
            let answer = work(next);
            runtime::send(next, "release", &[]);
            answer
        })
    }
}

/// Every move of `player` with its worth, the best first.
fn weighed_moves(this: Id, player: Id) -> Vec<(isize, Id)> {
    let model = kept(this, MODEL);
    if model == 0 || player == 0 {
        return Vec::new();
    }
    let ahead = LookAhead {
        model: Model::new(model),
        player,
    };
    let left = property_get(this, "gkDepth").unwrap_or(0) as isize;
    if left <= 0 {
        return Vec::new();
    }
    let board = runtime::send(model, "copy", &[]);
    let mut weighed: Vec<(isize, Id)> = moves_for(board, player)
        .into_iter()
        .map(|step| {
            let worth = ahead.after(board, step, |next| ahead.worth(next, left - 1, isize::MIN, isize::MAX));
            runtime::send(step, "setValue:", &[worth as usize]);
            // The move outlives the board it came from.
            (
                worth,
                runtime::send(runtime::send(step, "retain", &[]), "autorelease", &[]),
            )
        })
        .collect();
    runtime::send(board, "release", &[]);
    weighed.sort_by_key(|&(worth, _)| std::cmp::Reverse(worth));
    weighed
}

/// One of the first `count` by the strategist's source, the first without one.
fn pick(this: Id, moves: &[(isize, Id)], count: usize) -> Id {
    let source = kept(this, RANDOM);
    let count = count.min(moves.len());
    let chosen = if source == 0 || count < 2 {
        0
    } else {
        runtime::send(source, "nextIntWithUpperBound:", &[count])
    };
    moves.get(chosen).map_or(0, |&(_, step)| step)
}

fn best(this: Id, player: Id) -> Id {
    let moves = weighed_moves(this, player);
    let equal = moves.iter().take_while(|step| step.0 == moves[0].0).count();
    pick(this, &moves, equal)
}

extern "C" fn best_for_player(this: Id, _: Sel, player: Id) -> Id {
    best(this, player)
}

extern "C" fn best_for_active(this: Id, _: Sel) -> Id {
    best(this, active_player(kept(this, MODEL)))
}

extern "C" fn random_of_best(this: Id, _: Sel, player: Id, count: isize) -> Id {
    pick(this, &weighed_moves(this, player), count.max(0) as usize)
}

/// A position reached in games played by chance.
struct Position {
    step: Id,
    /// The place among the players of who made the move that led here.
    mover: Option<usize>,
    before: usize,
    next: Vec<usize>,
    opened: bool,
    plays: f64,
    wins: f64,
}

struct Playing {
    model: Model,
    positions: Vec<Position>,
    /// The strategist's own source, or 0 for the phone's.
    source: Id,
    random: Generator,
    exploration: f64,
}

impl Playing {
    fn add(&mut self, step: Id, mover: Option<usize>, before: usize) -> usize {
        self.positions.push(Position {
            step: runtime::send(step, "retain", &[]),
            mover,
            before,
            next: Vec::new(),
            opened: false,
            plays: 0.0,
            wins: 0.0,
        });
        self.positions.len() - 1
    }

    /// The next position to try: a new one, or one that did well or was tried little.
    fn promising(&self, from: usize) -> usize {
        let tries = self.positions[from].plays.max(1.0).ln();
        let promise = |&index: &usize| {
            let position = &self.positions[index];
            if position.plays == 0.0 {
                f64::INFINITY
            } else {
                position.wins / position.plays + self.exploration * (2.0 * tries / position.plays).sqrt()
            }
        };
        let next = &self.positions[from].next;
        *next
            .iter()
            .max_by(|first, second| promise(first).total_cmp(&promise(second)))
            .unwrap_or(&from)
    }

    /// Who won, if the game is over.
    fn winner(&self, model: Id, players: &[Id]) -> Option<usize> {
        players.iter().position(|&player| self.model.has_won(model, player))
    }

    fn below(&mut self, count: usize) -> usize {
        if self.source == 0 {
            self.random.below(count as u64) as usize
        } else {
            runtime::send(self.source, "nextIntWithUpperBound:", &[count]).min(count - 1)
        }
    }

    /// Plays one game on `model`, first over known positions and then by chance.
    fn play(&mut self, model: Id, players: &[Id]) {
        let mut here = 0;
        while self.positions[here].opened && !self.positions[here].next.is_empty() {
            here = self.promising(here);
            runtime::send(model, "applyGameModelUpdate:", &[self.positions[here].step]);
        }
        let mut winner = self.winner(model, players);
        if winner.is_none() && !self.positions[here].opened {
            let mover = active_player(model);
            let place = players.iter().position(|&player| same_player(player, mover));
            for step in moves_for(model, mover) {
                let new = self.add(step, place, here);
                self.positions[here].next.push(new);
            }
            self.positions[here].opened = true;
        }
        for _ in 0..LONGEST_PLAY {
            if winner.is_some() {
                break;
            }
            let moves = moves_for(model, active_player(model));
            if moves.is_empty() {
                break;
            }
            let step = moves[self.below(moves.len())];
            runtime::send(model, "applyGameModelUpdate:", &[step]);
            winner = self.winner(model, players);
        }
        loop {
            let position = &mut self.positions[here];
            position.plays += 1.0;
            position.wins += match winner {
                Some(player) if Some(player) == position.mover => 1.0,
                Some(_) => 0.0,
                None => 0.5,
            };
            if here == 0 {
                break;
            }
            here = position.before;
        }
    }
}

extern "C" fn played_best(this: Id, _: Sel) -> Id {
    let model = kept(this, MODEL);
    if model == 0 {
        return 0;
    }
    let mut playing = Playing {
        model: Model::new(model),
        positions: Vec::new(),
        source: kept(this, RANDOM),
        random: Generator::System,
        exploration: property_get(this, "gkExploration").map_or(1.0, |value| value as i64 as f64),
    };
    playing.add(0, None, 0);
    let players = collections::array_items(runtime::send(model, "players", &[]));
    for _ in 0..(property_get(this, "gkBudget").unwrap_or(0) as isize).max(1) {
        with_pool(|| {
            let board = runtime::send(model, "copy", &[]);
            playing.play(board, &players);
            runtime::send(board, "release", &[]);
        });
    }
    let tried = |index: &&usize| playing.positions[**index].plays as u64;
    let best = playing.positions[0].next.iter().max_by_key(tried);
    let step = best.map_or(0, |&index| runtime::send(playing.positions[index].step, "retain", &[]));
    for position in playing.positions {
        runtime::send(position.step, "release", &[]);
    }
    handed_over(step)
}
