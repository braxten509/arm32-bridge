//! Reading a whole database file into rows; `super::database_writing` writes changed ones back.
//!
//! Used by `super::stores`. Uses `super::{shapes, sqlite_file, state, tables}` and `core_data::plist`.
//!
//! The rows of a store are all kept in memory, so looking things up never touches the file. Reading goes by what
//! the file itself says about its tables, so one made by an iPhone, or by an earlier version of the model, is
//! read just the same: what an entity or field was called before is looked for too.
//!
//! Main parts, in order: `Loaded`, `load`, the file's own description (`Old`), links between rows, and `fit`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::cells::to_plain;
use super::shapes::{Field, Kind, Model, Sort};
use super::sqlite_file::{Database, Trouble};
use super::state::{Cell, Kept, Key, Place, Row};
use super::tables::{
    entity_column_in, has_column, inverse_of, is_ordered_there, join_named, join_of, order_column, table_of, Join,
    Names,
};
use crate::apple::core_data::plist;

/// Big data either lies in the row, after this byte, or in a file whose name follows the other one.
pub(super) const HERE: u8 = 1;
const IN_FILE: u8 = 2;

/// A file's rows. Links are places in `rows`, from 1 (0 is nothing).
#[derive(Default)]
pub(super) struct Loaded {
    pub(super) rows: Vec<(Place, Row)>,
    pub(super) highest: HashMap<usize, i64>,
    pub(super) uuid: String,
    pub(super) metadata: Vec<(String, plist::Value)>,
}

/// What a file says about its entities: number and table by name.
struct Old {
    entities: HashMap<String, (i64, String)>,
    highest: HashMap<String, i64>,
}

fn text(cell: Option<&Cell>) -> String {
    match cell {
        Some(Cell::Text(text)) => text.to_string(),
        _ => String::new(),
    }
}

fn whole(cell: Option<&Cell>) -> i64 {
    match cell {
        Some(Cell::Whole(number)) => *number,
        Some(Cell::Real(number)) => *number as i64,
        _ => 0,
    }
}

impl Old {
    fn read(database: &Database) -> Result<Old, Trouble> {
        let rows = database.rows("SELECT Z_ENT, Z_NAME, Z_SUPER, Z_MAX FROM Z_PRIMARYKEY")?;
        let known: HashMap<i64, (String, i64)> = rows
            .iter()
            .map(|row| (whole(row.first()), (text(row.get(1)), whole(row.get(2)))))
            .collect();
        let mut entities = HashMap::new();
        let mut highest = HashMap::new();
        for row in &rows {
            let (number, name) = (whole(row.first()), text(row.get(1)));
            let mut top = number;
            // Never further up than there are entities, should a file go round in a circle.
            for _ in 0..known.len() {
                match known.get(&top) {
                    Some((_, above)) if known.contains_key(above) => top = *above,
                    _ => break,
                }
            }
            let table = known.get(&top).map_or_else(String::new, |(name, _)| table_of(name));
            let most = highest.entry(table.clone()).or_insert(0);
            *most = whole(row.get(3)).max(*most);
            entities.insert(name, (number, table));
        }
        Ok(Old { entities, highest })
    }

    fn entity(&self, model: &Model, place: usize) -> Option<&(i64, String)> {
        let shape = &model.shapes[place];
        self.entities
            .get(&shape.name)
            .or_else(|| self.entities.get(&shape.before))
    }

    /// The table with an entity's rows.
    fn table(&self, model: &Model, place: usize) -> &str {
        self.entity(model, place).map_or("", |(_, table)| table)
    }

    /// The same for an entity that may have come in above others only in a later version of the model.
    fn table_of_kin(&self, model: &Model, place: usize) -> &str {
        let tables = model.shapes[place].kin.iter().map(|&kin| self.table(model, kin));
        tables.into_iter().find(|table| !table.is_empty()).unwrap_or("")
    }
}

/// What a field has in rows that were saved before there was such a field.
fn usual_value(field: &Field) -> Cell {
    match &field.sort {
        Sort::Attribute {
            kind,
            transformer,
            default,
            ..
        } if *default != 0 => to_plain(&Kept::cell(*default), *kind, transformer),
        _ => Cell::Nothing,
    }
}

/// The column of the file that holds a field now, or held it under an earlier name.
fn column_in(columns: &[String], names: &Names, field: &Field) -> Option<usize> {
    let find = |name: &str| columns.iter().position(|column| column == name);
    names
        .column(field)
        .and_then(find)
        .or_else(|| find(&format!("Z{}", field.before.to_uppercase())))
}

/// Unwraps big data; `folder` holds the files of those that lie apart.
fn unwrapped(cell: Cell, folder: &str) -> Cell {
    let Cell::Bytes(bytes) = &cell else {
        return cell;
    };
    match bytes.split_first() {
        Some((&HERE, rest)) => Cell::Bytes(rest.into()),
        Some((&IN_FILE, rest)) => {
            let name = String::from_utf8_lossy(rest);
            let name = name.trim_end_matches('\0');
            let safe = !name.is_empty() && name.chars().all(|part| part.is_ascii_alphanumeric() || part == '-');
            let bytes = safe.then(|| std::fs::read(format!("{folder}/{name}")).ok()).flatten();
            bytes.map_or(Cell::Nothing, |bytes| Cell::Bytes(bytes.into()))
        }
        _ => cell,
    }
}

/// The hidden folder beside a store for what lies apart.
pub(super) fn folder_beside(path: &str) -> String {
    let (folder, file) = path.rsplit_once('/').unwrap_or((".", path));
    let name = file.rsplit_once('.').map_or(file, |(name, _)| name);
    format!("{folder}/.{name}_SUPPORT")
}

/// Reads everything.
pub(super) fn load(database: &Database, model: &Model, path: &str) -> Result<Loaded, Trouble> {
    let old = Old::read(database)?;
    let names = Names::of(model);
    let mut loaded = Loaded::default();
    read_metadata(database, &mut loaded)?;
    // Where a row of a table of the file went, from 1.
    let mut found: HashMap<(String, i64), Key> = HashMap::new();
    // Links to one object, as numbers until all rows are there: row, field, table, number, place in the order.
    let mut links: Vec<(Key, usize, String, i64, i64)> = Vec::new();
    let folder = format!("{}/_EXTERNAL_DATA", folder_beside(path));
    for (place, shape) in model.shapes.iter().enumerate() {
        let Some((number, table)) = old.entity(model, place) else {
            continue;
        };
        let columns = database.columns(table)?;
        let at = |name: &str| columns.iter().position(|column| column == name);
        let (Some(row_number), Some(version)) = (at("Z_PK"), at("Z_OPT")) else {
            continue;
        };
        let most = loaded.highest.entry(shape.root).or_insert(0);
        *most = old.highest.get(table).copied().unwrap_or(0).max(*most);
        for row in database.rows(&format!("SELECT * FROM {table} WHERE Z_ENT = {number} ORDER BY Z_PK"))? {
            let old_number = whole(row.get(row_number));
            let key = loaded.rows.len() as Key + 1;
            let mut cells = vec![Cell::Nothing; shape.fields.len()];
            for (index, field) in shape.fields.iter().enumerate() {
                if !has_column(field) {
                    continue;
                }
                let Some(cell) = column_in(&columns, &names, field).and_then(|column| row.get(column)) else {
                    cells[index] = usual_value(field);
                    continue;
                };
                match &field.sort {
                    Sort::Attribute { kind, apart, .. } => {
                        cells[index] = if *apart && matches!(kind, Kind::Bytes | Kind::Transformed) {
                            unwrapped(cell.clone(), &folder)
                        } else {
                            cell.clone()
                        };
                    }
                    Sort::Link(link) if *cell != Cell::Nothing => {
                        let order = [&field.name, &field.before]
                            .into_iter()
                            .find_map(|name| at(&order_column(name)));
                        let order = order.and_then(|column| row.get(column));
                        let target = old.table_of_kin(model, link.to).to_string();
                        links.push((key, index, target, whole(Some(cell)), whole(order)));
                    }
                    _ => {}
                }
            }
            found.insert((table.clone(), old_number), key);
            let row = Row {
                shape: place,
                version: whole(row.get(version)),
                cells,
            };
            loaded.rows.push(((shape.root, old_number), row));
        }
    }
    connect(&mut loaded, model, &found, links);
    read_joins(database, &mut loaded, model, &old, &found)?;
    renumber(&mut loaded);
    Ok(loaded)
}

/// Fills in the links to one object, and at the other end the objects that name it.
fn connect(
    loaded: &mut Loaded,
    model: &Model,
    found: &HashMap<(String, i64), Key>,
    links: Vec<(Key, usize, String, i64, i64)>,
) {
    let mut children: HashMap<(Key, usize), Vec<(i64, Key)>> = HashMap::new();
    for (key, index, table, number, order) in links {
        let Some(&target) = found.get(&(table, number)) else {
            continue;
        };
        let row = &mut loaded.rows[key as usize - 1].1;
        row.cells[index] = Cell::One(target);
        let inverse = model.shapes[row.shape].fields[index]
            .link()
            .and_then(|link| link.inverse.clone());
        let there = &model.shapes[loaded.rows[target as usize - 1].1.shape];
        let back = inverse.and_then(|name| there.place(&name));
        if let Some(back) = back.filter(|&back| there.fields[back].link().is_some_and(|link| link.many)) {
            children.entry((target, back)).or_default().push((order, key));
        }
    }
    for ((key, index), mut list) in children {
        list.sort();
        let list = list.into_iter().map(|(_, child)| child).collect();
        loaded.rows[key as usize - 1].1.cells[index] = Cell::Many(Arc::new(list));
    }
}

/// The joining table a file has for a relationship, which may have had another name on either side.
fn join_in(
    database: &Database,
    model: &Model,
    field: &Field,
    number: &dyn Fn(usize) -> i64,
) -> Result<Option<Join>, Trouble> {
    let inverse = field.link().and_then(|link| inverse_of(model, link));
    for mine in [&field.name, &field.before] {
        for theirs in [inverse.map(|field| &*field.name), inverse.map(|field| &*field.before)] {
            let join = join_named(model, field, number, (mine, theirs));
            if let Some(join) = join {
                if database.columns(&join.table)?.contains(&join.theirs) {
                    return Ok(Some(join));
                }
            }
        }
    }
    Ok(None)
}

/// Asks a joining table for the numbers of this side's objects and of those they are linked to, in order.
fn question_for(columns: &[String], join: &Join) -> Option<String> {
    let has = |name: &String| columns.contains(name);
    // Without a fitting name it is the only other one.
    let is_other = |name: &&String| **name != join.theirs && !name.starts_with("Z_FOK");
    let mine = if has(&join.mine) {
        &join.mine
    } else {
        columns.iter().find(is_other)?
    };
    let order = if has(&join.order) { &join.order } else { &join.theirs };
    Some(format!(
        "SELECT {mine}, {} FROM {} ORDER BY {mine}, {order}",
        join.theirs, join.table
    ))
}

/// Reads relationships to many whose other side doesn't say whose it is.
fn read_joins(
    database: &Database,
    loaded: &mut Loaded,
    model: &Model,
    old: &Old,
    found: &HashMap<(String, i64), Key>,
) -> Result<(), Trouble> {
    let number = |place: usize| old.entity(model, place).map_or(0, |(number, _)| *number);
    for (place, shape) in model.shapes.iter().enumerate() {
        for field in shape
            .fields
            .iter()
            .filter(|field| field.owner == place && field.saved())
        {
            let Some(link) = field.link().filter(|link| link.many) else {
                continue;
            };
            let (my_table, their_table) = (old.table(model, place), old.table_of_kin(model, link.to));
            let question = match join_in(database, model, field, &number)? {
                Some(join) => question_for(&database.columns(&join.table)?, &join),
                // On an iPhone the objects of a relationship without a way back each say whose they are.
                None if link.inverse.is_none() && !their_table.is_empty() => {
                    let columns = database.columns(their_table)?;
                    let named = |name: &str| format!("{}{}", number(field.owner), name.to_uppercase());
                    let names = [&field.name, &field.before].map(|name| named(name));
                    let Some(name) = names.iter().find(|name| columns.contains(&format!("Z{name}"))) else {
                        continue;
                    };
                    let order = order_column(name);
                    let order = if columns.contains(&order) { &order } else { "Z_PK" };
                    let question =
                        format!("SELECT Z{name}, Z_PK FROM {their_table} WHERE Z{name} > 0 ORDER BY Z{name}, {order}");
                    Some(question)
                }
                None => None,
            };
            let Some(question) = question else {
                continue;
            };
            let mut lists: HashMap<Key, Vec<Key>> = HashMap::new();
            for row in database.rows(&question)? {
                let me = found.get(&(my_table.to_string(), whole(row.first())));
                let other = found.get(&(their_table.to_string(), whole(row.get(1))));
                if let (Some(&me), Some(&other)) = (me, other) {
                    lists.entry(me).or_default().push(other);
                }
            }
            for (key, list) in lists {
                let row = &mut loaded.rows[key as usize - 1].1;
                if let Some(index) = model.shapes[row.shape].place(&field.name) {
                    row.cells[index] = Cell::Many(Arc::new(list));
                }
            }
        }
    }
    Ok(())
}

/// Gives another number to rows that share one, which happens when two tables have become one.
fn renumber(loaded: &mut Loaded) {
    let mut taken: HashSet<Place> = HashSet::new();
    for ((root, number), _) in &loaded.rows {
        let most = loaded.highest.entry(*root).or_insert(0);
        *most = (*most).max(*number);
    }
    for (place, _) in &mut loaded.rows {
        if !taken.insert(*place) {
            let most = loaded.highest.entry(place.0).or_insert(0);
            *most += 1;
            place.1 = *most;
            taken.insert(*place);
        }
    }
}

fn read_metadata(database: &Database, loaded: &mut Loaded) -> Result<(), Trouble> {
    let rows = database.rows("SELECT Z_UUID, Z_PLIST FROM Z_METADATA")?;
    if let Some(row) = rows.first() {
        loaded.uuid = text(row.first());
        if let Some(Cell::Bytes(bytes)) = row.get(1) {
            if let Some(plist::Value::Dict(entries)) = plist::parse(bytes) {
                loaded.metadata = entries;
            }
        }
    }
    Ok(())
}

/// A file's metadata alone.
pub(super) fn metadata(database: &Database) -> Result<Loaded, Trouble> {
    let mut loaded = Loaded::default();
    read_metadata(database, &mut loaded)?;
    Ok(loaded)
}

/// How a file goes with a model.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Fit {
    Just,
    /// It holds the same entities and values, but lays them out in another way, as an iPhone may.
    OtherLayout,
    /// It was made for another version of the model.
    OtherModel,
}

/// Compares the file's tables with those the model needs.
pub(super) fn fit(database: &Database, model: &Model) -> Result<Fit, Trouble> {
    let old = Old::read(database)?;
    let names = Names::of(model);
    if old.entities.len() != model.shapes.len() {
        return Ok(Fit::OtherModel);
    }
    let mut fit = Fit::Just;
    for (root, shape) in model.shapes.iter().enumerate() {
        let Some((number, table)) = old.entities.get(&shape.name) else {
            return Ok(Fit::OtherModel);
        };
        if *table != table_of(&model.shapes[shape.root].name) {
            return Ok(Fit::OtherModel);
        }
        if *number != shape.number {
            fit = Fit::OtherLayout;
        }
        if shape.root != root {
            continue;
        }
        let columns = database.columns(table)?;
        let mut wanted = HashSet::new();
        for &place in &shape.kin {
            for field in model.shapes[place].fields.iter().filter(|field| field.owner == place) {
                wanted.extend(names.column(field).map(str::to_string));
                if field.saved() && !is_laid_out(database, model, field, &names, &columns)? {
                    fit = Fit::OtherLayout;
                }
            }
        }
        let plain = columns.into_iter().filter(|column| {
            !column.starts_with("Z_") && !column[1..].starts_with(|first: char| first.is_ascii_digit())
        });
        if plain.collect::<HashSet<_>>() != wanted {
            return Ok(Fit::OtherModel);
        }
    }
    Ok(fit)
}

/// Whether a file has what a relationship needs besides a column of its own.
fn is_laid_out(
    database: &Database,
    model: &Model,
    field: &Field,
    names: &Names,
    columns: &[String],
) -> Result<bool, Trouble> {
    let Some(link) = field.link() else {
        return Ok(true);
    };
    if let Some(join) = join_of(model, field, &|place| model.shapes[place].number) {
        let there = database.columns(&join.table)?;
        let mut needed = vec![&join.mine, &join.theirs];
        needed.extend(link.ordered.then_some(&join.order));
        return Ok(needed.into_iter().all(|name| there.contains(name)));
    }
    let Some(name) = names.column(field) else {
        return Ok(true);
    };
    let has_kinds = model.shapes[model.shapes[link.to].root].kin.len() > 1;
    Ok((!has_kinds || entity_column_in(columns, name).is_some())
        && (!is_ordered_there(model, link) || columns.contains(&order_column(&field.name))))
}
