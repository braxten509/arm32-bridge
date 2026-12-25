//! Reading a whole database file into rows, and writing changed rows back.
//!
//! Used by `super::stores`. Uses `super::{shapes, sqlite_file, state, tables}` and `core_data::plist`.
//!
//! The rows of a store are all kept in memory, so looking things up never touches the file. Reading goes by what
//! the file itself says about its tables, so one made by an iPhone, or by an earlier version of the model, is
//! read just the same: what an entity or field was called before is looked for too.
//!
//! Main parts, in order: `Loaded`, `load`, the file's own description (`Old`), links between rows, `matches`,
//! `Write`, `write`, `write_all`, `RowWriter` and `write_metadata`.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::shapes::{Field, Kind, Model, Sort};
use super::sqlite_file::{Database, Statement, Trouble};
use super::state::{Cell, Key, Place, Row};
use super::tables::{
    entity_column_in, has_column, inverse_of, join_of, kept_by_children, order_column, table_of, Names,
};
use crate::apple::core_data::plist;

/// Big data either lies in the row, after this byte, or in a file whose name follows the other one.
const HERE: u8 = 1;
const IN_FILE: u8 = 2;
/// The gap between the numbers that say an order, as things may be put between.
const ORDER_STEP: i64 = 1024;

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
            match std::fs::read(format!("{folder}/{name}")) {
                Ok(bytes) if safe => Cell::Bytes(bytes.into()),
                _ => Cell::Nothing,
            }
        }
        _ => cell,
    }
}

/// The hidden folder beside a store for data that lies apart.
fn data_folder(path: &str) -> String {
    let (folder, file) = path.rsplit_once('/').unwrap_or((".", path));
    let name = file.rsplit_once('.').map_or(file, |(name, _)| name);
    format!("{folder}/.{name}_SUPPORT/_EXTERNAL_DATA")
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
    let folder = data_folder(path);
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
                        let order = at(&order_column(field)).and_then(|column| row.get(column));
                        let target = old.table(model, link.to).to_string();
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

/// Reads the tables of relationships that are to many on both sides.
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
            let (Some(join), Some(link)) = (join_of(model, field, &number), field.link()) else {
                continue;
            };
            let columns = database.columns(&join.table)?;
            let has = |name: &String| columns.contains(name);
            if !has(&join.theirs) {
                continue;
            }
            // Without a fitting name it is the only other one.
            let mine = if has(&join.mine) {
                &join.mine
            } else {
                match columns
                    .iter()
                    .find(|name| **name != join.theirs && !name.starts_with("Z_FOK"))
                {
                    Some(other) => other,
                    None => continue,
                }
            };
            let order = if has(&join.order) { &join.order } else { &join.theirs };
            let question = format!(
                "SELECT {mine}, {} FROM {} ORDER BY {mine}, {order}",
                join.theirs, join.table
            );
            let (my_table, their_table) = (old.table(model, place), old.table(model, link.to));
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

/// Whether the file's tables are just those the model needs.
pub(super) fn matches(database: &Database, model: &Model) -> Result<bool, Trouble> {
    let old = Old::read(database)?;
    let names = Names::of(model);
    if old.entities.len() != model.shapes.len() {
        return Ok(false);
    }
    for (root, shape) in model.shapes.iter().enumerate() {
        let Some((number, table)) = old.entities.get(&shape.name) else {
            return Ok(false);
        };
        if *number != shape.number || *table != table_of(&model.shapes[shape.root].name) {
            return Ok(false);
        }
        if shape.root != root {
            continue;
        }
        let columns = database.columns(table)?;
        let mut wanted = HashSet::new();
        for &place in &shape.kin {
            for field in model.shapes[place].fields.iter().filter(|field| field.owner == place) {
                wanted.extend(names.column(field).map(str::to_string));
                if let Some(join) = join_of(model, field, &|place| model.shapes[place].number) {
                    if field.saved() && database.columns(&join.table)?.is_empty() {
                        return Ok(false);
                    }
                }
            }
        }
        let plain = columns.into_iter().filter(|column| {
            !column.starts_with("Z_") && !column[1..].starts_with(|first: char| first.is_ascii_digit())
        });
        if plain.collect::<HashSet<_>>() != wanted {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A row to be written; without a new one it is removed.
pub(super) struct Write {
    pub(super) place: Place,
    pub(super) old: Option<Arc<Row>>,
    pub(super) new: Option<Arc<Row>>,
}

/// Writes changed rows, all or none; `at` says where a linked object lies and of which entity it is.
pub(super) fn write(
    database: &Database,
    model: &Model,
    writes: &[Write],
    highest: &HashMap<usize, i64>,
    at: &dyn Fn(Key) -> Option<(i64, usize)>,
) -> Result<(), Trouble> {
    in_one_go(database, || write_all(database, model, writes, highest, at))
}

/// The same as a part of a change that is under way.
pub(super) fn write_all(
    database: &Database,
    model: &Model,
    writes: &[Write],
    highest: &HashMap<usize, i64>,
    at: &dyn Fn(Key) -> Option<(i64, usize)>,
) -> Result<(), Trouble> {
    let mut rows = RowWriter {
        database,
        model,
        names: Names::of(model),
        columns: HashMap::new(),
        ready: None,
    };
    for write in writes {
        rows.write(write, at)?;
    }
    drop(rows);
    // An order is only known from its own side, so those go last.
    for ordered in [false, true] {
        for write in writes {
            write_lists(database, model, write, ordered, at)?;
        }
    }
    for (&root, most) in highest {
        let number = model.shapes[root].number;
        database.run(
            &format!("UPDATE Z_PRIMARYKEY SET Z_MAX = {most} WHERE Z_ENT = {number}"),
            &[],
        )?;
    }
    Ok(())
}

/// Runs `work` as one change of the file; nothing of it stays if a part fails.
pub(super) fn in_one_go(database: &Database, work: impl FnOnce() -> Result<(), Trouble>) -> Result<(), Trouble> {
    database.run("BEGIN IMMEDIATE", &[])?;
    let done = work().and_then(|()| database.run("COMMIT", &[]));
    if done.is_err() {
        // The first trouble is the one to tell; undoing can only fail when there is nothing to undo.
        let _ = database.run("ROLLBACK", &[]);
    }
    done
}

/// Writes one row after another. What is the same for many of them is worked out once.
struct RowWriter<'all> {
    database: &'all Database,
    model: &'all Model,
    names: Names,
    /// Of each table, by its topmost entity.
    columns: HashMap<usize, Vec<String>>,
    /// The last command, as the next row often needs the same.
    ready: Option<(String, Statement<'all>)>,
}

impl RowWriter<'_> {
    fn write(&mut self, write: &Write, at: &dyn Fn(Key) -> Option<(i64, usize)>) -> Result<(), Trouble> {
        let (root, number) = write.place;
        let table = table_of(&self.model.shapes[root].name);
        let Some(row) = &write.new else {
            return self.run(format!("DELETE FROM {table} WHERE Z_PK = ?"), &[Cell::Whole(number)]);
        };
        let shape = &self.model.shapes[row.shape];
        if let Entry::Vacant(empty) = self.columns.entry(root) {
            empty.insert(self.database.columns(&table)?);
        }
        let mut set = vec!["Z_ENT", "Z_OPT"];
        let mut values = vec![Cell::Whole(shape.number), Cell::Whole(row.version)];
        for (field, cell) in shape.fields.iter().zip(&row.cells) {
            let Some(name) = self.names.column(field) else {
                continue;
            };
            let value = match (cell, &field.sort) {
                (Cell::One(key), _) => {
                    let target = at(*key);
                    if let Some(extra) = entity_column_in(&self.columns[&root], name) {
                        set.push(extra);
                        let number = target.map(|(_, shape)| self.model.shapes[shape].number);
                        values.push(number.map_or(Cell::Nothing, Cell::Whole));
                    }
                    target.map_or(Cell::Nothing, |(number, _)| Cell::Whole(number))
                }
                (Cell::Bytes(bytes), Sort::Attribute { apart: true, .. }) => {
                    Cell::Bytes([&[HERE], &bytes[..]].concat().into())
                }
                (cell, _) => cell.clone(),
            };
            set.push(name);
            values.push(value);
        }
        values.push(Cell::Whole(number));
        let command = if write.old.is_some() {
            format!("UPDATE {table} SET {} = ? WHERE Z_PK = ?", set.join(" = ?, "))
        } else {
            let marks = "?, ".repeat(set.len());
            format!("INSERT INTO {table} ({}, Z_PK) VALUES ({marks}?)", set.join(", "))
        };
        self.run(command, &values)
    }

    fn run(&mut self, command: String, values: &[Cell]) -> Result<(), Trouble> {
        if let Some((_, statement)) = self.ready.as_ref().filter(|(known, _)| *known == command) {
            return statement.run(values);
        }
        let statement = self.database.prepare(&command)?;
        statement.run(values)?;
        self.ready = Some((command, statement));
        Ok(())
    }
}

fn write_lists(
    database: &Database,
    model: &Model,
    write: &Write,
    ordered: bool,
    at: &dyn Fn(Key) -> Option<(i64, usize)>,
) -> Result<(), Trouble> {
    let Some(shape) = write
        .new
        .as_ref()
        .or(write.old.as_ref())
        .map(|row| &model.shapes[row.shape])
    else {
        return Ok(());
    };
    let number = write.place.1;
    for (index, field) in shape.fields.iter().enumerate() {
        let Some(link) = field
            .link()
            .filter(|link| link.many && link.ordered == ordered && field.saved())
        else {
            continue;
        };
        let list = |row: &Option<Arc<Row>>| match row.as_ref().map(|row| &row.cells[index]) {
            Some(Cell::Many(list)) => list.clone(),
            _ => Arc::default(),
        };
        let new = list(&write.new);
        if list(&write.old) == new {
            continue;
        }
        let places = new.iter().filter_map(|&key| at(key)).zip(1..);
        if kept_by_children(model, link).is_some() {
            let Some(inverse) = inverse_of(model, link).filter(|_| ordered) else {
                continue;
            };
            let table = table_of(&model.shapes[model.shapes[link.to].root].name);
            let column = order_column(inverse);
            for ((child, _), order) in places {
                let order = order * ORDER_STEP;
                database.run(
                    &format!("UPDATE {table} SET {column} = {order} WHERE Z_PK = {child}"),
                    &[],
                )?;
            }
            continue;
        }
        let Some(join) = join_of(model, field, &|place| model.shapes[place].number) else {
            continue;
        };
        database.run(
            &format!("DELETE FROM {} WHERE {} = {number}", join.table, join.mine),
            &[],
        )?;
        for ((other, _), order) in places {
            let command = if ordered {
                format!(
                    "INSERT OR REPLACE INTO {} ({}, {}, {}) VALUES ({number}, {other}, {})",
                    join.table,
                    join.mine,
                    join.theirs,
                    join.order,
                    order * ORDER_STEP
                )
            } else {
                format!(
                    "INSERT OR IGNORE INTO {} ({}, {}) VALUES ({number}, {other})",
                    join.table, join.mine, join.theirs
                )
            };
            database.run(&command, &[])?;
        }
    }
    Ok(())
}

/// Says what the file is.
pub(super) fn write_metadata(
    database: &Database,
    uuid: &str,
    metadata: &[(String, plist::Value)],
) -> Result<(), Trouble> {
    let bytes = plist::to_binary(&plist::Value::Dict(metadata.to_vec()));
    database.run(
        "INSERT OR REPLACE INTO Z_METADATA (Z_VERSION, Z_UUID, Z_PLIST) VALUES (1, ?, ?)",
        &[Cell::Text(uuid.into()), Cell::Bytes(bytes.into())],
    )
}
