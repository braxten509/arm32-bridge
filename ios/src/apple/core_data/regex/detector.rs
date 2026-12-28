//! What `NSDataDetector` finds in text: links and mail addresses, phone numbers, dates, addresses and flights.
//!
//! Used by `super` (the detector's methods) and the text view, whose links it finds. Uses `fancy_regex` and
//! `core_data::dates` for the calendar.
//!
//! Main parts, in order: `Item`, `find` and `find_in`, then links, phone numbers, dates, addresses and flights.
//!
//! What counts was measured with Apple's own detector.

use std::ops::Range;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use fancy_regex::Regex;

use crate::apple::core_data::dates::{civil_from_days, days_from_civil, unix_to_wall, wall_to_unix};
use crate::apple::core_data::string::Range as Span;
use crate::apple::core_data::system_version::newer_rules;

// `NSTextCheckingType`
pub const DATE: u64 = 1 << 3;
pub const ADDRESS: u64 = 1 << 4;
pub const LINK: u64 = 1 << 5;
pub const PHONE: u64 = 1 << 11;
pub const TRANSIT: u64 = 1 << 12;
pub(super) const ALL: u64 = DATE | ADDRESS | LINK | PHONE | TRANSIT;

/// Something found, and what it says.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// The address to open.
    Link(String),
    Phone(String),
    /// Seconds since 1970, and how long it lasts.
    Date(f64, f64),
    /// The parts by the keys Apple names them with.
    Address(Vec<(&'static str, String)>),
    Transit(Vec<(&'static str, String)>),
}

impl Item {
    pub(super) fn kind(&self) -> u64 {
        match self {
            Item::Link(_) => LINK,
            Item::Phone(_) => PHONE,
            Item::Date(..) => DATE,
            Item::Address(_) => ADDRESS,
            Item::Transit(_) => TRANSIT,
        }
    }
}

type Found = (Range<usize>, Item);
type Captures<'t> = fancy_regex::Captures<'t, str>;

/// Everything of the asked `kinds` in `text`, in order and none inside another; the places count bytes.
pub(crate) fn find(text: &str, kinds: u64) -> Vec<Found> {
    let mut all: Vec<Found> = Vec::new();
    // What comes first wins over what would overlap it.
    type Finder = fn(&str) -> Vec<Found>;
    let finders: [(u64, Finder); 5] = [
        (LINK, links),
        (ADDRESS, addresses),
        (DATE, dates),
        (TRANSIT, flights),
        (PHONE, phones),
    ];
    let mut taken: Vec<Range<usize>> = Vec::new();
    for (kind, finder) in finders {
        for (range, item) in finder(text) {
            if taken
                .iter()
                .any(|other| other.start < range.end && range.start < other.end)
            {
                continue;
            }
            taken.push(range.clone());
            if kinds & kind != 0 {
                all.push((range, item));
            }
        }
    }
    all.sort_by_key(|(range, _)| range.start);
    all
}

/// The same for a range of a text in UTF-16 units; the places count units of the whole text.
pub fn find_in(units: &[u16], kinds: u64, range: Span) -> Vec<(Span, Item)> {
    let end = range.location.saturating_add(range.length).min(units.len());
    let start = range.location.min(end);
    let text = String::from_utf16_lossy(&units[start..end]);
    let count = |part: &str| part.encode_utf16().count();
    let found = find(&text, kinds).into_iter().map(|(bytes, item)| {
        let place = Span {
            location: start + count(&text[..bytes.start]),
            length: count(&text[bytes]),
        };
        (place, item)
    });
    found.collect()
}

/// A pattern that is known to be well formed, made once.
fn made(place: &'static OnceLock<Regex>, pattern: impl FnOnce() -> String) -> &'static Regex {
    place.get_or_init(|| Regex::new(&pattern()).expect("a pattern of our own"))
}

fn each<'t>(regex: &Regex, text: &'t str) -> Vec<Captures<'t>> {
    regex.captures_iter(text).flatten().collect()
}

fn group<'t>(found: &Captures<'t>, name: &str) -> Option<&'t str> {
    found.name(name).map(|part| part.as_str())
}

// ----- Links -----

/// The endings of bare names that make them links; many two-letter ones are more often the end of a file's name.
const ENDINGS: &str = "com|org|net|edu|gov|mil|int|info|biz|name|mobi|app|dev|xyz|online|site|store|shop|blog|cloud|\
     games|game|club|live|news|tech|io|co|me|tv|gg|ai|to|ly|fm|uk|de|fr|jp|cn|ru|it|nl|es|ca|au|us|eu|ch|se|no|fi|dk|\
     be|at|br|in|kr|mx|nz|za|ie|pt|gr|cz|hu|ro|tr|ua|il|tw|hk|sg|my|th|vn|id|ph|ar|cl|pe";

fn links(text: &str) -> Vec<Found> {
    static LINKS: OnceLock<Regex> = OnceLock::new();
    let regex = made(&LINKS, || {
        let rest = r#"[^\s<>"“”«»]"#;
        let name = r"[\p{L}\p{N}](?:[\p{L}\p{N}\-]*[\p{L}\p{N}])?\.";
        let whole = format!(r"\b[A-Za-z][A-Za-z0-9+.\-]*://{rest}+");
        let short = format!(r"\b(?:mailto|tel|sms|facetime|facetime-audio|maps|news):{rest}+");
        let mail = r"[A-Za-z0-9._%+\-]+@(?:[A-Za-z0-9\-]+\.)+[A-Za-z]{2,}";
        let bare = format!(r"(?<![\w@.\-])(?:www\.(?:{name})+\p{{L}}{{2,}}|(?:{name})+(?i:{ENDINGS}))");
        let after = format!(r"(?![\w\-@]|\.\w)(?::\d+)?(?:[/?#]{rest}*)?");
        format!("(?<whole>{whole}|{short})|(?<mail>{mail})|(?<bare>{bare}{after})")
    });
    let found = each(regex, text).into_iter().filter_map(|found| {
        let part = found.get(0)?;
        let shown = trimmed(part.as_str());
        let address = if group(&found, "mail").is_some() {
            format!("mailto:{shown}")
        } else if group(&found, "bare").is_some() {
            // iOS 26 and later take a bare web name as a secure one.
            let scheme = if newer_rules() { "https" } else { "http" };
            format!("{scheme}://{shown}")
        } else {
            shown.to_string()
        };
        Some((part.start()..part.start() + shown.len(), Item::Link(address)))
    });
    found.collect()
}

/// A link without the signs of the sentence around it.
fn trimmed(link: &str) -> &str {
    let mut link = link;
    while let Some(last) = link.chars().last() {
        let opens = |sign: char| link.matches(sign).count();
        let ends = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '’' | '…' => true,
            ')' => opens(')') > opens('('),
            ']' => opens(']') > opens('['),
            '}' => opens('}') > opens('{'),
            _ => false,
        };
        if !ends {
            break;
        }
        link = &link[..link.len() - last.len_utf8()];
    }
    link
}

// ----- Phone numbers -----

fn phones(text: &str) -> Vec<Found> {
    static PHONES: OnceLock<Regex> = OnceLock::new();
    let regex = made(&PHONES, || {
        let grouped = r"(?:\+?\d{1,3}[ .\-]?)?\(\d{2,4}\)[ .\-]?\d{3,4}[ .\-]?\d{3,4}|\+\d{1,3}(?:[ .\-]\d{2,8}){1,4}";
        let national = r"(?:1[ .\-])?\d{3}[ .\-]\d{3}[ .\-]\d{4}|\d{3}[\-.]\d{4}";
        let plain = r"\+?\d{7,15}|911";
        let extension = r"(?:\s*(?i:ext\.?|extension|x)\s*(?<extension>\d{1,6}))?";
        format!(r"(?<![\w.+/\-])(?<number>{grouped}|{national}|{plain}){extension}(?![\w/]|[.\-]\d)")
    });
    let found = each(regex, text).into_iter().filter_map(|found| {
        let part = found.get(0)?;
        let number = group(&found, "number")?;
        let number = match group(&found, "extension") {
            Some(extension) => format!("{number};{extension}"),
            None => number.to_string(),
        };
        Some((part.range(), Item::Phone(number)))
    });
    found.collect()
}

// ----- Dates -----

const MONTHS: &str = "Jan(?:uary)?|Feb(?:ruary)?|Mar(?:ch)?|Apr(?:il)?|May|June?|July?|Aug(?:ust)?|Sept?(?:ember)?|\
     Oct(?:ober)?|Nov(?:ember)?|Dec(?:ember)?";
const WEEKDAYS: &str = "(?:Mon|Tues?|Wed(?:nes)?|Thu(?:rs)?|Fri|Sat(?:ur)?|Sun)(?:day)?";
const NOON: i64 = 12;
const DAY: f64 = 86_400.0;

/// A time of day as a pattern; `mark` tells the groups of one from another's.
fn time_pattern(mark: &str) -> String {
    format!(
        r"(?:(?<hour{mark}>\d{{1,2}}):(?<minute{mark}>\d{{2}})(?::(?<second{mark}>\d{{2}}))?(?:\s*(?<half{mark}>[ap])\.?m\b\.?)?|(?<whole{mark}>\d{{1,2}})\s*(?<side{mark}>[ap])\.?m\b\.?|(?<noon{mark}>noon|midnight))"
    )
}

fn date_pattern() -> String {
    let ending = "(?:st|nd|rd|th)?";
    [
        format!(r"(?:{WEEKDAYS}\.?,?\s+)?(?<name>{MONTHS})\.?\s+(?<day>\d{{1,2}}){ending}\b(?:,?\s+(?<year>\d{{4}})\b)?"),
        format!(
            r"(?:{WEEKDAYS}\.?,?\s+)?(?<day2>\d{{1,2}}){ending}\.?\s+(?:of\s+)?(?<name2>{MONTHS})\b\.?(?:,?\s+(?<year2>\d{{4}})\b)?"
        ),
        r"(?<year3>\d{4})-(?<month3>\d{1,2})-(?<day3>\d{1,2})".into(),
        r"(?<month4>\d{1,2})/(?<day4>\d{1,2})(?:/(?<year4>\d{4}|\d{2}))?".into(),
        r"(?<near>today|tonight|tomorrow|yesterday)(?!-)\b".into(),
    ]
    .join("|")
}

fn dates(text: &str) -> Vec<Found> {
    static DATES: OnceLock<Regex> = OnceLock::new();
    let regex = made(&DATES, || {
        let (date, first) = (date_pattern(), time_pattern(""));
        // The first time of "from 3 to 5 pm" may leave its half of the day to the second.
        let (from, to) = (
            r"(?<from>\d{1,2})(?::(?<from_minute>\d{2}))?(?:\s*(?<from_half>[ap])\.?m\.?)?",
            time_pattern("_to"),
        );
        let stretch = format!(r"(?:from\s+)?{from}\s*(?:to|-|–|until)\s*{to}(?:\s*,?\s*(?:on\s+)?(?:{date}))");
        let inner = date
            .replace("(?<", "(?<d_")
            .replace("(?<d_!", "(?<!")
            .replace("(?<d_=", "(?<=");
        let dated = format!(r"(?:{inner})(?:(?:,|T|\s+at|\s+@)?\s*(?:{first}))?");
        let timed = time_pattern("_only");
        format!(r"(?i)(?<![\w/.\-:])(?:{stretch}|{dated}|{timed})(?![\w/:]|[.\-]\d)")
    });
    let found = each(regex, text).into_iter().filter_map(|found| {
        let (seconds, length) = read_date(&found)?;
        Some((found.get(0)?.range(), Item::Date(seconds, length)))
    });
    found.collect()
}

fn number(found: &Captures, name: &str) -> Option<i64> {
    group(found, name)?.parse().ok()
}

fn month_named(name: &str) -> Option<i64> {
    let starts = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let name = name.to_lowercase();
    starts
        .iter()
        .position(|start| name.starts_with(start))
        .map(|at| at as i64 + 1)
}

/// Hour, minute and second of the groups with this mark.
fn time_of(found: &Captures, mark: &str) -> Option<(i64, i64, i64)> {
    let named = |name: &str| format!("{name}{mark}");
    if let Some(name) = group(found, &named("noon")) {
        return Some((if name.eq_ignore_ascii_case("noon") { NOON } else { 0 }, 0, 0));
    }
    let hour = number(found, &named("hour")).or_else(|| number(found, &named("whole")))?;
    let half = group(found, &named("half")).or_else(|| group(found, &named("side")));
    let minute = number(found, &named("minute")).unwrap_or(0);
    let second = number(found, &named("second")).unwrap_or(0);
    let hour = in_half(hour, half);
    (hour < 24 && minute < 60 && second < 60).then_some((hour, minute, second))
}

fn in_half(hour: i64, half: Option<&str>) -> i64 {
    match half.map(|half| half.eq_ignore_ascii_case("p")) {
        Some(true) if hour < NOON => hour + NOON,
        Some(false) if hour == NOON => 0,
        _ => hour,
    }
}

/// When a match is, as seconds since 1970, and how long it lasts.
fn read_date(found: &Captures) -> Option<(f64, f64)> {
    let now = unix_to_wall(
        0,
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |past| past.as_secs_f64()),
    );
    let today = (now / DAY).floor() as i64;
    let ends = time_of(found, "_to");
    let mark = if ends.is_some() { "" } else { "d_" };
    let named = |name: &str| format!("{mark}{name}");
    let month_of = |name: &str| group(found, &named(name)).and_then(month_named);
    let whole = |name: &str| number(found, &named(name));
    let days_away = group(found, &named("near")).map(|word| match word.to_lowercase().as_str() {
        "tomorrow" => 1,
        "yesterday" => -1,
        _ => 0,
    });
    let month = month_of("name").or_else(|| month_of("name2"));
    let month = month.or_else(|| whole("month3")).or_else(|| whole("month4"));
    let day = ["day", "day2", "day3", "day4"].into_iter().find_map(whole);
    let year = ["year", "year2", "year3", "year4"].into_iter().find_map(whole);
    let year = year.map(|year| if year < 100 { year + 2000 } else { year });
    let starts = number(found, "from").filter(|_| ends.is_some()).map(|hour| {
        let half = ["from_half", "half_to", "side_to"]
            .into_iter()
            .find_map(|name| group(found, name));
        (in_half(hour, half), number(found, "from_minute").unwrap_or(0), 0)
    });
    let time = starts
        .or_else(|| time_of(found, ""))
        .or_else(|| time_of(found, "_only"));
    let seconds_of = |(hour, minute, second): (i64, i64, i64)| (hour * 3600 + minute * 60 + second) as f64;
    let days = match month.zip(day) {
        Some((month, day)) => {
            let this_year = civil_from_days(today).0;
            let real = |year: i64| {
                let days = days_from_civil(year, month, day);
                (civil_from_days(days) == (year, month, day)).then_some(days)
            };
            match year {
                Some(year) => real(year)?,
                // Without a year it is the nearest such day.
                None => {
                    let near = (this_year - 1..=this_year + 1).filter_map(real);
                    near.min_by_key(|days| (days - today).abs())?
                }
            }
        }
        None => today + days_away.unwrap_or(0),
    };
    let wall = days as f64 * DAY + seconds_of(time.unwrap_or((NOON, 0, 0)));
    let length = starts
        .zip(ends)
        .map_or(0.0, |(from, to)| seconds_of(to) - seconds_of(from));
    Some((wall_to_unix(0, wall), length.max(0.0)))
}

// ----- Addresses and flights -----

fn named_parts(found: &Captures, names: &[&'static str]) -> Vec<(&'static str, String)> {
    let part = |name: &&'static str| Some((*name, group(found, name)?.trim().to_string()));
    names.iter().filter_map(part).collect()
}

fn addresses(text: &str) -> Vec<Found> {
    static ADDRESSES: OnceLock<Regex> = OnceLock::new();
    let regex = made(&ADDRESSES, || {
        let street = r"(?<Street>\d{1,6}\s+[A-Z0-9][\w.'’#\- ]*?(?:,\s*(?:Apt|Suite|Ste|Unit|Floor|#)\.?\s*[\w\-]+)?)";
        let city = r"(?<City>[A-Z][\p{L}.'’\- ]*?)";
        let country = r"(?:,?\s+(?<Country>USA|U\.S\.A\.|United States(?: of America)?|Canada))?";
        format!(
            r"(?<![\w\-]){street}\s*[,\n]\s*{city}\s*,\s*(?<State>[A-Z]{{2}})\s+(?<ZIP>\d{{5}}(?:-\d{{4}})?)\b{country}"
        )
    });
    let found = each(regex, text).into_iter().filter_map(|found| {
        let parts = named_parts(&found, &["Street", "City", "State", "ZIP", "Country"]);
        Some((found.get(0)?.range(), Item::Address(parts)))
    });
    found.collect()
}

fn flights(text: &str) -> Vec<Found> {
    static FLIGHTS: OnceLock<Regex> = OnceLock::new();
    let regex = made(&FLIGHTS, || {
        r"(?i:\bflight\s+)(?<all>[A-Z][A-Z0-9]\s?(?<Flight>\d{1,4}))\b".into()
    });
    let found = each(regex, text).into_iter().filter_map(|found| {
        let parts = named_parts(&found, &["Flight"]);
        Some((found.name("all")?.range(), Item::Transit(parts)))
    });
    found.collect()
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::{find, Item, ALL};

    #[own_test]
    fn links_and_numbers_stand_out_from_the_text_around_them() {
        let found = |text: &str| {
            let items = find(text, ALL).into_iter();
            items
                .map(|(range, item)| (text[range].to_string(), item))
                .collect::<Vec<_>>()
        };
        let link = |shown: &str, address: &str| (shown.to_string(), Item::Link(address.into()));
        assert_eq!(
            found("(www.example.com)."),
            [link("www.example.com", "http://www.example.com")]
        );
        let brackets = "http://example.com/a_(b)";
        assert_eq!(found(brackets), [link(brackets, brackets)]);
        assert_eq!(
            found("mail a.b@example.com!"),
            [link("a.b@example.com", "mailto:a.b@example.com")]
        );
        assert_eq!(found("file.txt, version 1.2.3.4, 12345"), []);
        let phone = Item::Phone("1-800-555-0199;12".into());
        assert_eq!(
            found("1-800-555-0199 ext. 12"),
            [("1-800-555-0199 ext. 12".to_string(), phone)]
        );
        assert!(matches!(found("2026-03-05")[..], [(_, Item::Date(..))]));
    }
}
