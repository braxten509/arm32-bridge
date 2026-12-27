//! How a model's objects lie in a database file: the names of tables and columns, as on an iPhone.
//!
//! Used by `super::database`. Uses `super::{shapes, sqlite_file}`.
//!
//! The layout is the one anybody finds who opens such a file with a database tool: a table `ZPERSON` for each
//! topmost entity with the columns `Z_PK` (number), `Z_ENT` (entity) and `Z_OPT` (how often it was saved), one
//! column `ZNAME` for each attribute and for each relationship to one object, and a table such as `Z_1TAGS` for
//! relationships that are to many on both sides.
//!
//! `Z_PRIMARYKEY` lists the entities and `Z_METADATA` says what the
//! file is.
//!
//! Main parts, in order: `Names` with the column names, `Join` and `join_of`, and `create`.

use std::collections::HashMap;

use super::shapes::{Field, Kind, Link, Model, Sort};
use super::sqlite_file::{Database, Trouble};

/// The column for each field that has one, by the entity that declares it and its name.
pub(super) struct Names(HashMap<(usize, String), String>);

/// Whether a field is a column of its entity's own table.
pub(super) fn has_column(field: &Field) -> bool {
    field.saved() && field.link().is_none_or(|link| !link.many)
}

pub(super) fn table_of(topmost: &str) -> String {
    format!("Z{}", topmost.to_uppercase())
}

impl Names {
    pub(super) fn of(model: &Model) -> Names {
        let mut names = HashMap::new();
        for (root, shape) in model.shapes.iter().enumerate() {
            if shape.root != root {
                continue;
            }
            let mut used: Vec<String> = Vec::new();
            for &place in &shape.kin {
                let own = model.shapes[place].fields.iter();
                for field in own.filter(|field| field.owner == place && has_column(field)) {
                    let plain = format!("Z{}", field.name.to_uppercase());
                    // Two entities below one topmost entity may both have a "name".
                    let name = std::iter::once(plain.clone())
                        .chain((1..).map(|more| format!("{plain}{more}")))
                        .find(|name| !used.contains(name))
                        .expect("there is always another number");
                    used.push(name.clone());
                    names.insert((place, field.name.clone()), name);
                }
            }
        }
        Names(names)
    }

    pub(super) fn column(&self, field: &Field) -> Option<&str> {
        self.0.get(&(field.owner, field.name.clone())).map(String::as_str)
    }
}

/// The table of a relationship that is to many on both sides, as one side sees it.
pub(super) struct Join {
    pub(super) table: String,
    /// The column with the numbers of this side's objects.
    pub(super) mine: String,
    pub(super) theirs: String,
    /// The column with the place in the order, if the relationship has one.
    pub(super) order: String,
}

/// The field at the other end of a relationship.
pub(super) fn inverse_of<'a>(model: &'a Model, link: &Link) -> Option<&'a Field> {
    let target = &model.shapes[link.to];
    let place = target.place(link.inverse.as_deref()?)?;
    Some(&target.fields[place])
}

/// Whether the objects of a to-many relationship each say themselves whose they are.
pub(super) fn kept_by_children<'a>(model: &'a Model, link: &Link) -> Option<&'a Field> {
    inverse_of(model, link).filter(|inverse| inverse.link().is_some_and(|back| !back.many) && inverse.saved())
}

/// The joining table of a to-many relationship; `number` gives an entity's number in the file.
pub(super) fn join_of(model: &Model, field: &Field, number: &dyn Fn(usize) -> i64) -> Option<Join> {
    join_named(model, field, number, (&field.name, None))
}

/// The same for a file in which this side, and maybe the other one too, goes by another name.
pub(super) fn join_named(
    model: &Model,
    field: &Field,
    number: &dyn Fn(usize) -> i64,
    names: (&str, Option<&str>),
) -> Option<Join> {
    let link = field.link().filter(|link| link.many)?;
    if kept_by_children(model, link).is_some() {
        return None;
    }
    let mine = (number(field.owner), names.0.to_uppercase());
    let inverse = inverse_of(model, link);
    let theirs = match inverse {
        Some(inverse) => {
            let name = names.1.unwrap_or(&inverse.name);
            (number(inverse.owner), name.to_uppercase())
        }
        None => (number(link.to), String::new()),
    };
    // Both sides have to come to the same table.
    let named_after = if inverse.is_some() { (&mine).min(&theirs) } else { &mine };
    let self_link = mine == theirs;
    let column = format!("Z_{}{}", theirs.0, mine.1);
    Some(Join {
        table: format!("Z_{}{}", named_after.0, named_after.1),
        mine: if self_link {
            column.clone()
        } else if inverse.is_none() {
            "REFLEXIVE".into()
        } else {
            format!("Z_{}{}", mine.0, theirs.1)
        },
        order: format!("Z_FOK_{}", &column[2..]),
        theirs: if self_link { "REFLEXIVE".into() } else { column },
    })
}

/// The column with a child's place among its parent's ordered children.
pub(super) fn order_column(name: &str) -> String {
    format!("Z_FOK_{}", name.to_uppercase())
}

/// Whether the objects at the other end of a to-one relationship keep this side in an order.
pub(super) fn is_ordered_there(model: &Model, link: &Link) -> bool {
    let back = inverse_of(model, link).and_then(Field::link);
    back.is_some_and(|back| back.many && back.ordered)
}

fn column_type(sort: &Sort) -> &'static str {
    match sort {
        Sort::Attribute { kind, .. } => match kind {
            Kind::Whole | Kind::Flag => "INTEGER",
            Kind::Decimal => "DECIMAL",
            Kind::Real => "FLOAT",
            Kind::Text | Kind::Address => "VARCHAR",
            Kind::Date => "TIMESTAMP",
            Kind::Bytes | Kind::Uuid | Kind::Transformed | Kind::Unknown => "BLOB",
        },
        _ => "INTEGER",
    }
}

/// Makes the tables of an empty file.
pub(super) fn create(database: &Database, model: &Model, names: &Names) -> Result<(), Trouble> {
    let number = |place: usize| model.shapes[place].number;
    for command in [
        "CREATE TABLE Z_PRIMARYKEY (Z_ENT INTEGER PRIMARY KEY, Z_NAME VARCHAR, Z_SUPER INTEGER, Z_MAX INTEGER)",
        "CREATE TABLE Z_METADATA (Z_VERSION INTEGER PRIMARY KEY, Z_UUID VARCHAR(255), Z_PLIST BLOB)",
        "CREATE TABLE Z_MODELCACHE (Z_CONTENT BLOB)",
    ] {
        database.run(command, &[])?;
    }
    let mut joined: Vec<String> = Vec::new();
    for (root, shape) in model.shapes.iter().enumerate() {
        let above = shape.parent.map_or(0, number);
        database.run(
            &format!(
                "INSERT INTO Z_PRIMARYKEY VALUES ({}, '{}', {above}, 0)",
                shape.number, shape.name
            ),
            &[],
        )?;
        if shape.root != root {
            continue;
        }
        let table = table_of(&shape.name);
        let mut columns = vec!["Z_PK INTEGER PRIMARY KEY, Z_ENT INTEGER, Z_OPT INTEGER".to_string()];
        let mut indexed = Vec::new();
        if shape.kin.len() > 1 {
            indexed.push("Z_ENT".to_string());
        }
        for &place in &shape.kin {
            let own = model.shapes[place].fields.iter().filter(|field| field.owner == place);
            for field in own.filter(|field| field.saved()) {
                if let Some(join) = join_of(model, field, &number) {
                    if joined.contains(&join.table) {
                        continue;
                    }
                    let ordered = |field: &Field| field.link().is_some_and(|link| link.ordered);
                    let mut parts = vec![format!("{} INTEGER, {} INTEGER", join.mine, join.theirs)];
                    if ordered(field) {
                        parts.push(format!("{} INTEGER", join.order));
                    }
                    let back = field.link().and_then(|link| inverse_of(model, link));
                    if let Some(other) = back
                        .filter(|back| ordered(back) && (back.owner, &back.name) != (field.owner, &field.name))
                        .and_then(|back| join_of(model, back, &number))
                    {
                        parts.push(format!("{} INTEGER", other.order));
                    }
                    parts.push(format!("PRIMARY KEY ({}, {})", join.mine, join.theirs));
                    database.run(&format!("CREATE TABLE {} ({})", join.table, parts.join(", ")), &[])?;
                    database.run(
                        &format!(
                            "CREATE INDEX {}_{}_INDEX ON {} ({}, {})",
                            join.table, join.theirs, join.table, join.theirs, join.mine
                        ),
                        &[],
                    )?;
                    joined.push(join.table);
                }
                let Some(name) = names.column(field) else {
                    continue;
                };
                columns.push(format!("{name} {}", column_type(&field.sort)));
                if let Some(link) = field.link() {
                    indexed.push(name.to_string());
                    let target = &model.shapes[model.shapes[link.to].root];
                    if target.kin.len() > 1 {
                        columns.push(format!("{} INTEGER", entity_column(target.number, name)));
                    }
                    if is_ordered_there(model, link) {
                        columns.push(format!("{} INTEGER", order_column(&field.name)));
                    }
                }
            }
        }
        database.run(&format!("CREATE TABLE {table} ({})", columns.join(", ")), &[])?;
        for name in indexed {
            database.run(&format!("CREATE INDEX {table}_{name}_INDEX ON {table} ({name})"), &[])?;
        }
    }
    Ok(())
}

/// The extra column that says of which entity an object is, where there are several kinds.
fn entity_column(number: i64, name: &str) -> String {
    format!("Z{number}_{}", &name[1..])
}

/// The one of a table's columns that is an `entity_column` for the relationship in the column `name`.
pub(super) fn entity_column_in<'a>(columns: &'a [String], name: &str) -> Option<&'a String> {
    columns.iter().find(|column| {
        column.strip_prefix('Z').is_some_and(|rest| {
            let digits = rest.chars().take_while(char::is_ascii_digit).count();
            digits > 0 && rest[digits..].strip_prefix('_') == Some(&name[1..])
        })
    })
}
