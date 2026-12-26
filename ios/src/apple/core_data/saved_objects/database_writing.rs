//! Writing changed rows back into a database file, laid out as an iPhone does.
//!
//! Used by `super::stores`. Uses `super::{database, shapes, sqlite_file, state, tables}` and `core_data::plist`.
//!
//! Main parts, in order: `Write`, `write`, `write_all`, `RowWriter` and `write_metadata`.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::database::HERE;
use super::shapes::{Model, Sort};
use super::sqlite_file::{Database, Statement, Trouble};
use super::state::{Cell, Key, Place, Row};
use super::tables::{entity_column_in, inverse_of, join_of, kept_by_children, order_column, table_of, Names};
use crate::apple::core_data::plist;

/// The gap between the numbers that say an order, as things may be put between.
const ORDER_STEP: i64 = 1024;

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
                (cell, Sort::Link(_)) => {
                    let target = match cell {
                        Cell::One(key) => at(*key),
                        _ => None,
                    };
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
        let old = list(&write.old);
        if old == new {
            continue;
        }
        // Orders start at the second step, like an iPhone's.
        let places = new.iter().filter_map(|&key| at(key)).zip(2..);
        if kept_by_children(model, link).is_some() {
            let Some(inverse) = inverse_of(model, link).filter(|_| ordered) else {
                continue;
            };
            let table = table_of(&model.shapes[model.shapes[link.to].root].name);
            let column = order_column(&inverse.name);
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
        // Row by row, as the other side may keep an order of its own in the same table.
        let is_there: HashSet<Key> = new.iter().copied().collect();
        for (other, _) in old
            .iter()
            .filter(|key| !is_there.contains(key))
            .filter_map(|&key| at(key))
        {
            let (table, mine, theirs) = (&join.table, &join.mine, &join.theirs);
            database.run(
                &format!("DELETE FROM {table} WHERE {mine} = {number} AND {theirs} = {other}"),
                &[],
            )?;
        }
        for ((other, _), order) in places {
            let (table, mine, theirs) = (&join.table, &join.mine, &join.theirs);
            database.run(
                &format!("INSERT OR IGNORE INTO {table} ({mine}, {theirs}) VALUES ({number}, {other})"),
                &[],
            )?;
            if ordered {
                let order = format!("{} = {}", join.order, order * ORDER_STEP);
                database.run(
                    &format!("UPDATE {table} SET {order} WHERE {mine} = {number} AND {theirs} = {other}"),
                    &[],
                )?;
            }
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
