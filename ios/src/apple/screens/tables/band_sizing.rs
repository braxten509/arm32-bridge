//! Height estimation and measurement for `UITableView` section headers and footers.
//!
//! Used by `super` and `super::sections`. Uses `super::{geometry, headings, sizing}`,
//! `crate::apple::screens::{controls, views}`, `crate::apple::shared::{counted, properties}`,
//! `crate::apple_objects::runtime`, and `crate::loader::linked_sdk`.
//!
//! Main parts, in order: constants, `Edge` and `Words`, initial band estimation, grouped and
//! visible band measurement, and grouped multi-line title height math.

use super::geometry::{self, BandState};
use super::sizing::{default_side_margin, is_grouped, is_inset_grouped, round_pixel};
use super::{ask_f64, get_id, headings, is_turn, string, tell};
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::screens::controls;
use crate::apple::screens::views::{built_for_ios6, screen_points};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::linked_sdk::built_with_sdk_at_least;

/// How high plain headings are when automatic, since iOS 7 and before.
const PLAIN_HEIGHT: [f64; 2] = [28.0, 22.0];
const GROUPED_TITLE_HEIGHT_IOS6: f64 = 46.0;
const GROUPED_GAP_IOS6: f64 = 10.0;
/// Automatic plain section header top padding introduced in iOS 15.
const AUTO_TOP_PADDING: f64 = 22.0;
const TOP_PADDING_SDK: u32 = 15;
const AUTO_ESTIMATE_SDK: u32 = 11;
/// Grouped header/footer base heights and per-extra-line increments on modern iOS.
const GROUPED_FIRST_HEADER: f64 = 166.0 / 3.0;
const GROUPED_AFTER_FOOTER_HEADER: f64 = 136.0 / 3.0;
const GROUPED_OTHER_HEADER: f64 = 38.0;
const GROUPED_FOOTER_BASE: f64 = 30.0;
const GROUPED_HEADER_LINE_STEP: f64 = 18.0;
const GROUPED_FOOTER_LINE_STEP: f64 = 16.0;
const GROUPED_FONT_SIZE: f64 = 13.0;
const GROUPED_EMPTY_HALF: f64 = 17.5;

/// Above or below a section's rows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Edge {
    Header,
    Footer,
}

/// Selector and property names for one section edge.
pub(super) struct Words {
    pub(super) height: &'static str,
    pub(super) estimated: &'static str,
    pub(super) title: &'static str,
    pub(super) view: &'static str,
    pub(super) will_show: &'static str,
    pub(super) ended: &'static str,
    pub(super) usual_height: &'static str,
    pub(super) usual_estimated: &'static str,
}

const HEADER: Words = Words {
    height: "tableView:heightForHeaderInSection:",
    estimated: "tableView:estimatedHeightForHeaderInSection:",
    title: "tableView:titleForHeaderInSection:",
    view: "tableView:viewForHeaderInSection:",
    will_show: "tableView:willDisplayHeaderView:forSection:",
    ended: "tableView:didEndDisplayingHeaderView:forSection:",
    usual_height: "sectionHeaderHeight",
    usual_estimated: "estimatedSectionHeaderHeight",
};
const FOOTER: Words = Words {
    height: "tableView:heightForFooterInSection:",
    estimated: "tableView:estimatedHeightForFooterInSection:",
    title: "tableView:titleForFooterInSection:",
    view: "tableView:viewForFooterInSection:",
    will_show: "tableView:willDisplayFooterView:forSection:",
    ended: "tableView:didEndDisplayingFooterView:forSection:",
    usual_height: "sectionFooterHeight",
    usual_estimated: "estimatedSectionFooterHeight",
};

impl Edge {
    pub(super) fn words(self) -> &'static Words {
        match self {
            Edge::Header => &HEADER,
            Edge::Footer => &FOOTER,
        }
    }

    pub(super) fn is_footer(self) -> bool {
        self == Edge::Footer
    }
}

/// Plain-table top padding above a section header (22 pt on iOS 15+ when automatic).
pub(super) fn plain_top_padding(table: Id, has_header: bool) -> f64 {
    if !has_header || is_grouped(table) || built_for_ios6() {
        return 0.0;
    }
    let stored = property_get(table, "sectionHeaderTopPadding").map(f64::from_bits);
    match stored {
        Some(value) if value.is_finite() && value >= 0.0 => value,
        _ if built_with_sdk_at_least(TOP_PADDING_SDK) => AUTO_TOP_PADDING,
        _ => 0.0,
    }
}

/// Empty grouped header gap (ceil of 17.5 pt to pixel, 17.6667 at 3x).
pub(super) fn grouped_empty_header() -> f64 {
    if built_for_ios6() {
        return GROUPED_GAP_IOS6;
    }
    let scale = screen_points().2.max(1.0);
    (GROUPED_EMPTY_HALF * scale).ceil() / scale
}

/// Empty grouped footer gap (floor of 17.5 pt to pixel, 17.3333 at 3x).
pub(super) fn grouped_empty_footer() -> f64 {
    if built_for_ios6() {
        return GROUPED_GAP_IOS6;
    }
    let scale = screen_points().2.max(1.0);
    (GROUPED_EMPTY_HALF * scale).floor() / scale
}

pub(super) fn title_of(table: Id, section: usize, edge: Edge) -> Id {
    tell(get_id(table, "dataSource"), edge.words().title, &[table, section]).unwrap_or(0)
}

/// The view a game has for a heading, retained; `0` for none.
pub(super) fn view_of(table: Id, section: usize, edge: Edge) -> Id {
    match tell(get_id(table, "delegate"), edge.words().view, &[table, section]) {
        None | Some(0) => 0,
        Some(view) => counted::retain(view),
    }
}

/// Computes the initial (or estimated) band state for one section edge.
pub(super) fn initial_band(
    table: Id,
    section: usize,
    edge: Edge,
    previous_had_footer: bool,
    table_width: f64,
) -> BandState {
    let words = edge.words();
    let delegate = get_id(table, "delegate");
    let told = ask_f64(delegate, words.height, table, section);
    if let Some(height) = told.filter(|&height| height.is_finite() && height >= 0.0) {
        return BandState {
            height,
            measured: true,
            fixed: true,
            has_content: height > 0.0,
            ..BandState::default()
        };
    }
    let delegate_automatic = told.is_some();
    let explicit_usual = property_get(table, words.usual_height)
        .map(f64::from_bits)
        .filter(|&height| height.is_finite() && height >= 0.0);

    let grouped = is_grouped(table);
    if !delegate_automatic {
        if let Some(fixed) = explicit_usual {
            if grouped {
                return BandState {
                    height: fixed,
                    measured: true,
                    fixed: true,
                    has_content: fixed > 0.0,
                    ..BandState::default()
                };
            }
            let has_heading = has_non_empty_title(table, section, edge) || responds_to_view(delegate, edge);
            return BandState {
                height: if has_heading { fixed } else { 0.0 },
                measured: true,
                fixed: true,
                has_content: has_heading && fixed > 0.0,
                ..BandState::default()
            };
        }
    }

    let est_setting = estimated_band_setting(table, edge);
    let delegate_est =
        ask_f64(delegate, words.estimated, table, section).filter(|&value| value.is_finite() && value >= 0.0);
    let estimating = !built_for_ios6() && (delegate_est.is_some_and(|value| value > 0.0) || est_setting != 0.0);

    if !grouped {
        return initial_plain_band(table, section, edge, table_width, estimating, delegate_est, est_setting);
    }

    let empty_gap = explicit_usual.unwrap_or_else(|| {
        if edge == Edge::Header {
            grouped_empty_header()
        } else {
            grouped_empty_footer()
        }
    });
    if estimating {
        let estimate = delegate_est
            .filter(|&value| value > 0.0)
            .or_else(|| (est_setting > 0.0).then_some(est_setting))
            .unwrap_or(empty_gap);
        return BandState {
            height: estimate,
            measured: false,
            has_content: false,
            ..BandState::default()
        };
    }
    measure_grouped_band(table, section, edge, previous_had_footer, table_width, explicit_usual)
}

/// Measures an unmeasured visible header or footer band and returns its height delta.
pub(super) fn measure_visible_band(table: Id, section: usize, edge: Edge, table_width: f64, turn: u64) -> f64 {
    let existing = geometry::with_plan(table, |plan| {
        plan.snapshot(section).map(|snap| snap.band(edge.is_footer()))
    })
    .flatten()
    .unwrap_or_default();
    let grouped = is_grouped(table);
    let measured_band = if existing.asked && existing.view != 0 && !headings::is_heading(existing.view) {
        let measured = headings::measure_heading_view(existing.view, table_width);
        if !is_turn(table, turn) {
            return 0.0;
        }
        let fallback = if grouped {
            if edge == Edge::Header {
                grouped_empty_header()
            } else {
                grouped_empty_footer()
            }
        } else {
            PLAIN_HEIGHT[usize::from(built_for_ios6())]
        };
        BandState {
            height: if measured > 0.0 { measured } else { fallback },
            measured: true,
            has_content: true,
            view: existing.view,
            asked: true,
            on_show: existing.on_show,
            fixed: existing.fixed,
        }
    } else if !grouped {
        let view = if existing.asked {
            existing.view
        } else {
            view_of(table, section, edge)
        };
        if !is_turn(table, turn) {
            if !existing.asked && view != 0 {
                counted::autorelease(view);
            }
            return 0.0;
        }
        if view != 0 {
            let measured = headings::measure_heading_view(view, table_width);
            if !is_turn(table, turn) {
                if !existing.asked {
                    counted::autorelease(view);
                }
                return 0.0;
            }
            let height = if measured > 0.0 {
                measured
            } else {
                PLAIN_HEIGHT[usize::from(built_for_ios6())]
            };
            BandState {
                height,
                measured: true,
                has_content: true,
                view,
                asked: true,
                on_show: existing.on_show,
                fixed: existing.fixed,
            }
        } else {
            BandState {
                height: PLAIN_HEIGHT[usize::from(built_for_ios6())],
                measured: true,
                has_content: true,
                asked: true,
                on_show: existing.on_show,
                fixed: existing.fixed,
                ..BandState::default()
            }
        }
    } else {
        let previous_had_footer = section > 0 && previous_section_has_footer(table, section - 1);
        let explicit_usual = property_get(table, edge.words().usual_height)
            .map(f64::from_bits)
            .filter(|&height| height.is_finite() && height >= 0.0);
        let measured = if existing.asked && existing.view != 0 && !existing.on_show {
            let height = headings::measure_heading_view(existing.view, table_width);
            let fallback = if edge == Edge::Header {
                grouped_empty_header()
            } else {
                grouped_empty_footer()
            };
            BandState {
                height: if height > 0.0 { height } else { fallback },
                measured: true,
                has_content: true,
                view: existing.view,
                asked: true,
                on_show: existing.on_show,
                fixed: existing.fixed,
            }
        } else if existing.asked {
            remeasure_grouped_existing(
                table,
                section,
                edge,
                previous_had_footer,
                table_width,
                explicit_usual,
                existing,
            )
        } else {
            measure_grouped_band(table, section, edge, previous_had_footer, table_width, explicit_usual)
        };
        if !is_turn(table, turn) {
            if !existing.asked && measured.view != 0 {
                counted::autorelease(measured.view);
            }
            return 0.0;
        }
        measured
    };

    if !is_turn(table, turn) {
        return 0.0;
    }
    geometry::with_plan(table, |plan| {
        let delta = plan.set_band_height(section, edge.is_footer(), measured_band.height);
        if let Some(section_plan) = plan.sections.get_mut(section) {
            let slot = section_plan.band_mut(edge.is_footer());
            slot.has_content = measured_band.has_content;
            slot.asked = measured_band.asked;
            if measured_band.view != 0 {
                slot.view = measured_band.view;
            }
        }
        delta
    })
    .unwrap_or(0.0)
}

/// Remeasures a grouped band whose view/title was already queried, without re-calling `viewForHeader/Footer`.
fn remeasure_grouped_existing(
    table: Id,
    section: usize,
    edge: Edge,
    previous_had_footer: bool,
    table_width: f64,
    explicit_usual: Option<f64>,
    existing: BandState,
) -> BandState {
    let title = title_of(table, section, edge);
    let is_system_titled = existing.view != 0 && property_get(existing.view, "headingLook").is_some();
    if existing.view != 0 && !is_system_titled {
        let measured = headings::measure_heading_view(existing.view, table_width);
        let fallback = if edge == Edge::Header {
            grouped_empty_header()
        } else {
            grouped_empty_footer()
        };
        return BandState {
            height: if measured > 0.0 { measured } else { fallback },
            measured: true,
            has_content: true,
            ..existing
        };
    }
    if title != 0 && !string::get(title).is_empty() {
        let height = if built_for_ios6() {
            GROUPED_TITLE_HEIGHT_IOS6
        } else {
            grouped_title_height(
                table,
                section,
                edge,
                &string::get(title),
                previous_had_footer,
                table_width,
            )
        };
        return BandState {
            height,
            measured: true,
            has_content: true,
            ..existing
        };
    }
    let empty_gap = explicit_usual.unwrap_or_else(|| {
        if edge == Edge::Header {
            grouped_empty_header()
        } else {
            grouped_empty_footer()
        }
    });
    BandState {
        height: empty_gap,
        measured: true,
        has_content: false,
        ..existing
    }
}

fn initial_plain_band(
    table: Id,
    section: usize,
    edge: Edge,
    table_width: f64,
    estimating: bool,
    delegate_est: Option<f64>,
    est_setting: f64,
) -> BandState {
    let age = usize::from(built_for_ios6());
    let delegate = get_id(table, "delegate");
    let has_title = has_non_empty_title(table, section, edge);
    let has_view_method = responds_to_view(delegate, edge);
    if !has_title && !has_view_method {
        return BandState {
            height: 0.0,
            measured: true,
            has_content: false,
            ..BandState::default()
        };
    }
    if !has_view_method {
        return BandState {
            height: PLAIN_HEIGHT[age],
            measured: true,
            has_content: true,
            ..BandState::default()
        };
    }
    if estimating {
        let estimate = delegate_est
            .filter(|&value| value > 0.0)
            .or_else(|| (est_setting > 0.0).then_some(est_setting))
            .unwrap_or(PLAIN_HEIGHT[age]);
        return BandState {
            height: estimate,
            measured: false,
            has_content: true,
            ..BandState::default()
        };
    }
    let view = view_of(table, section, edge);
    if view != 0 {
        let measured = headings::measure_heading_view(view, table_width);
        let height = if measured > 0.0 { measured } else { PLAIN_HEIGHT[age] };
        return BandState {
            height,
            measured: true,
            fixed: false,
            has_content: true,
            view,
            asked: true,
            on_show: false,
        };
    }
    BandState {
        height: if has_title { PLAIN_HEIGHT[age] } else { 0.0 },
        measured: true,
        has_content: has_title,
        asked: true,
        ..BandState::default()
    }
}

fn estimated_band_setting(table: Id, edge: Edge) -> f64 {
    let default_value = if built_with_sdk_at_least(AUTO_ESTIMATE_SDK) && !built_for_ios6() {
        -1.0
    } else {
        0.0
    };
    property_get(table, edge.words().usual_estimated)
        .map(f64::from_bits)
        .unwrap_or(default_value)
}

fn responds_to_view(delegate: Id, edge: Edge) -> bool {
    delegate != 0 && runtime::responds(delegate, edge.words().view)
}

fn has_non_empty_title(table: Id, section: usize, edge: Edge) -> bool {
    let title = title_of(table, section, edge);
    title != 0 && !string::get(title).is_empty()
}

fn previous_section_has_footer(table: Id, previous_section: usize) -> bool {
    let already_known = geometry::with_plan(table, |plan| {
        plan.sections
            .get(previous_section)
            .filter(|section_plan| section_plan.footer.measured)
            .map(|section_plan| section_plan.footer.has_content)
    })
    .flatten();
    if let Some(known) = already_known {
        return known;
    }
    has_non_empty_title(table, previous_section, Edge::Footer)
        || responds_to_view(get_id(table, "delegate"), Edge::Footer)
}

fn measure_grouped_band(
    table: Id,
    section: usize,
    edge: Edge,
    previous_had_footer: bool,
    table_width: f64,
    explicit_usual: Option<f64>,
) -> BandState {
    let delegate = get_id(table, "delegate");
    let view = if responds_to_view(delegate, edge) {
        view_of(table, section, edge)
    } else {
        0
    };
    if view != 0 {
        let measured = headings::measure_heading_view(view, table_width);
        let fallback = if edge == Edge::Header {
            grouped_empty_header()
        } else {
            grouped_empty_footer()
        };
        let height = if measured > 0.0 { measured } else { fallback };
        return BandState {
            height,
            measured: true,
            fixed: false,
            has_content: true,
            view,
            asked: true,
            on_show: false,
        };
    }
    let title = title_of(table, section, edge);
    if title != 0 && !string::get(title).is_empty() {
        let height = if built_for_ios6() {
            GROUPED_TITLE_HEIGHT_IOS6
        } else {
            grouped_title_height(
                table,
                section,
                edge,
                &string::get(title),
                previous_had_footer,
                table_width,
            )
        };
        return BandState {
            height,
            measured: true,
            has_content: true,
            asked: true,
            ..BandState::default()
        };
    }
    let empty_gap = explicit_usual.unwrap_or_else(|| {
        if edge == Edge::Header {
            grouped_empty_header()
        } else {
            grouped_empty_footer()
        }
    });
    BandState {
        height: empty_gap,
        measured: true,
        has_content: false,
        asked: true,
        ..BandState::default()
    }
}

fn grouped_title_height(
    table: Id,
    section: usize,
    edge: Edge,
    text: &str,
    previous_had_footer: bool,
    table_width: f64,
) -> f64 {
    let side = default_side_margin(table_width);
    let margins = controls::margins_of(table);
    let text_width = if is_inset_grouped(table) {
        (table_width - margins.left - margins.right - 2.0 * side).max(1.0)
    } else {
        (table_width - margins.left - margins.right).max(1.0)
    };
    let shown = if edge == Edge::Header && !newer_looks() {
        text.to_uppercase()
    } else {
        text.to_string()
    };
    let font = controls::system_font(0, GROUPED_FONT_SIZE);
    let one_line = controls::text_size("Xg", font, f64::INFINITY, 1).height.max(1.0);
    let wrapped = controls::text_size(&shown, font, text_width, 0).height;
    let lines = (wrapped / one_line).round().max(1.0);
    let extra = lines - 1.0;
    if edge == Edge::Header {
        let base = if section == 0 {
            round_pixel(GROUPED_FIRST_HEADER)
        } else if previous_had_footer {
            round_pixel(GROUPED_AFTER_FOOTER_HEADER)
        } else {
            GROUPED_OTHER_HEADER
        };
        round_pixel(base + extra * GROUPED_HEADER_LINE_STEP)
    } else {
        round_pixel(GROUPED_FOOTER_BASE + extra * GROUPED_FOOTER_LINE_STEP)
    }
}
