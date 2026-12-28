//! What each Game Center screen says: its title, its groups of rows, and where a row leads.
//!
//! Used by `super::screens`. Uses `super::{store, bundled, scores, achievements, leaderboards,
//! identity}`. It makes no views.
//!
//! Main parts, in order: `Page`, `Row` and `Section`, `title` and `sections`, and each page's rows.

use super::bundled::{definitions, name_of};
use super::identity::identity;
use super::{achievements, leaderboards, scores, store};
use crate::apple::services::extras;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Page {
    Dashboard,
    Profile,
    Achievements,
    Achievement(String),
    Leaderboards,
    Board(String),
    Set(String),
    Challenges,
}

impl Page {
    /// The page as a number and a name, to keep on a screen.
    pub(super) fn parts(&self) -> (isize, &str) {
        match self {
            Page::Dashboard => (0, ""),
            Page::Profile => (1, ""),
            Page::Achievements => (2, ""),
            Page::Achievement(name) => (3, name),
            Page::Leaderboards => (4, ""),
            Page::Board(name) => (5, name),
            Page::Set(name) => (6, name),
            Page::Challenges => (7, ""),
        }
    }

    pub(super) fn from_parts(number: isize, name: String) -> Page {
        match number {
            1 => Page::Profile,
            2 => Page::Achievements,
            3 => Page::Achievement(name),
            4 => Page::Leaderboards,
            5 => Page::Board(name),
            6 => Page::Set(name),
            7 => Page::Challenges,
            _ => Page::Dashboard,
        }
    }
}

#[derive(Default)]
pub(super) struct Row {
    pub title: String,
    /// A second line under the title; with none, `value` stands at the right.
    pub detail: String,
    pub value: String,
    pub opens: Option<Page>,
    /// The achievement whose picture stands before the title.
    pub picture: Option<String>,
}

pub(super) struct Section {
    pub heading: String,
    pub rows: Vec<Row>,
}

fn section(heading: &str, rows: Vec<Row>) -> Section {
    Section {
        heading: heading.to_string(),
        rows,
    }
}

fn line(title: &str, value: String) -> Row {
    Row {
        title: title.to_string(),
        value,
        ..Row::default()
    }
}

fn link(title: String, value: String, opens: Page) -> Row {
    Row {
        title,
        value,
        opens: Some(opens),
        ..Row::default()
    }
}

pub(super) fn title(page: &Page) -> String {
    match page {
        Page::Dashboard => "Game Center".to_string(),
        Page::Profile => "Profile".to_string(),
        Page::Achievements => "Achievements".to_string(),
        Page::Achievement(_) => "Achievement".to_string(),
        Page::Leaderboards => "Leaderboards".to_string(),
        Page::Board(name) => leaderboards::title_of(name),
        Page::Set(name) => set_title(name),
        Page::Challenges => "Challenges".to_string(),
    }
}

/// The page's groups of rows. Sends messages, so no lock may be held.
pub(super) fn sections(page: &Page) -> Vec<Section> {
    match page {
        Page::Dashboard => dashboard(),
        Page::Profile => profile(),
        Page::Achievements => achievement_list(),
        Page::Achievement(name) => one_achievement(name),
        Page::Leaderboards => board_list(),
        Page::Board(name) => one_board(name),
        Page::Set(name) => vec![section("", board_rows(leaderboards::set_members(name)))],
        Page::Challenges => vec![section("", vec![line("No Challenges", String::new())])],
    }
}

fn set_title(identifier: &str) -> String {
    let known = definitions().sets.iter().find(|known| known.identifier == identifier);
    known.map_or_else(|| name_of(identifier), |known| known.title.clone())
}

/// How many achievements are completed, of how many are known, and the points they are worth.
fn tally() -> (usize, usize, i64) {
    let known = achievements::all_identifiers();
    let done: Vec<String> = store::look(|record| {
        let completed = record.achievements.iter().filter(|progress| progress.percent >= 100.0);
        completed.map(|progress| progress.identifier.clone()).collect()
    });
    let points = done
        .iter()
        .filter_map(|identifier| definitions().achievement(identifier))
        .map(|known| known.points)
        .sum();
    (done.len(), known.len(), points)
}

fn dashboard() -> Vec<Section> {
    let (done, all, _) = tally();
    let player = Row {
        title: identity().name.clone(),
        detail: "Signed in on this phone".to_string(),
        opens: Some(Page::Profile),
        ..Row::default()
    };
    let boards = leaderboards::all_identifiers().len();
    vec![
        section("", vec![player]),
        section(
            "",
            vec![
                link(
                    "Achievements".to_string(),
                    format!("{done} of {all}"),
                    Page::Achievements,
                ),
                link("Leaderboards".to_string(), boards.to_string(), Page::Leaderboards),
            ],
        ),
    ]
}

fn profile() -> Vec<Section> {
    let (done, all, points) = tally();
    vec![
        section("Player", vec![line("Name", identity().name.clone())]),
        section(
            "This Game",
            vec![
                line("Achievements", format!("{done} of {all}")),
                line("Points", points.to_string()),
            ],
        ),
    ]
}

/// One achievement as a row, and whether it is completed. A hidden one that isn't gives none.
fn achievement_row(identifier: &str) -> Option<(bool, Row)> {
    let known = definitions().achievement(identifier);
    let percent = store::look(|record| record.progress(identifier).map_or(0.0, |progress| progress.percent));
    let done = percent >= 100.0;
    if !done && known.is_some_and(|known| known.hidden) {
        return None;
    }
    let words = known.map_or("", |known| if done { &known.after } else { &known.before });
    let state = if done {
        "Completed".to_string()
    } else {
        format!("{}%", percent.floor())
    };
    let row = Row {
        title: known.map_or_else(|| name_of(identifier), |known| known.title.clone()),
        detail: if words.is_empty() {
            state
        } else {
            format!("{state} · {words}")
        },
        opens: Some(Page::Achievement(identifier.to_string())),
        picture: Some(identifier.to_string()),
        ..Row::default()
    };
    Some((done, row))
}

fn achievement_list() -> Vec<Section> {
    let mut completed = Vec::new();
    let mut open = Vec::new();
    for identifier in achievements::all_identifiers() {
        match achievement_row(&identifier) {
            Some((true, row)) => completed.push(row),
            Some((false, row)) => open.push(row),
            None => {}
        }
    }
    let mut sections = Vec::new();
    if !completed.is_empty() {
        sections.push(section("Completed", completed));
    }
    if !open.is_empty() {
        sections.push(section("Not Completed", open));
    }
    if sections.is_empty() {
        sections.push(section("", vec![line("No Achievements", String::new())]));
    }
    sections
}

fn one_achievement(identifier: &str) -> Vec<Section> {
    let Some((_, mut row)) = achievement_row(identifier) else {
        return vec![section("", vec![line("Hidden Achievement", String::new())])];
    };
    row.opens = None;
    let points = definitions().achievement(identifier).map(|known| known.points);
    let mut rows = vec![row];
    if let Some(points) = points.filter(|&points| points > 0) {
        rows.push(line("Points", points.to_string()));
    }
    vec![section("", rows)]
}

fn board_rows(identifiers: Vec<String>) -> Vec<Row> {
    let mut rows: Vec<Row> = identifiers
        .into_iter()
        .map(|identifier| {
            let title = leaderboards::title_of(&identifier);
            link(title, String::new(), Page::Board(identifier))
        })
        .collect();
    if rows.is_empty() {
        rows.push(line("No Leaderboards", String::new()));
    }
    rows
}

fn board_list() -> Vec<Section> {
    let sets: Vec<Row> = definitions()
        .sets
        .iter()
        .map(|known| link(known.title.clone(), String::new(), Page::Set(known.identifier.clone())))
        .collect();
    let mut sections = Vec::new();
    if !sets.is_empty() {
        sections.push(section("Sets", sets));
    }
    sections.push(section("", board_rows(leaderboards::all_identifiers())));
    sections
}

fn one_board(identifier: &str) -> Vec<Section> {
    let known = leaderboards::described(identifier);
    let now = extras::now_since_2001();
    let round = known
        .and_then(|board| board.recurrence)
        .map(|recurrence| scores::round(recurrence, now, 0));
    let scopes = [
        ("Today", scores::TODAY),
        ("Past Week", scores::WEEK),
        ("All Time", scores::ALL_TIME),
    ];
    let rows = scopes
        .into_iter()
        .map(|(name, scope)| {
            let best = store::look(|record| scores::shown(record.scores(identifier), known, scope, now, round));
            let written = best.map_or_else(|| "No Score".to_string(), |score| scores::formatted(known, score.value));
            line(name, written)
        })
        .collect();
    let heading = if round.is_some() { "Current Round" } else { "Your Score" };
    vec![section(heading, rows)]
}
