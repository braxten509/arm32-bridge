//! What a function we do not have answers: "that failed" where 0 would mean "that worked".
//!
//! A game that hears "worked" goes on with something it never got. Used by `super::trap`.
//! Uses the table `missing_answers.tsv`, made from the public headers by
//! `tools/generate_missing_answers.py`.
//!
//! Main parts, in order: the table and `answer_of`.

const TABLE: &str = include_str!("missing_answers.tsv");

/// The answer for `name`; 0 for every function whose way of failing is not known.
pub(super) fn answer_of(name: &str) -> i64 {
    TABLE
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('\t'))
        .find(|(known, _)| *known == name)
        .and_then(|(_, answer)| answer.parse().ok())
        .unwrap_or(0)
}
