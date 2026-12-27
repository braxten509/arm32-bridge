//! Matrix copies and random matrices.
//!
//! Used by `super` (`matrix_kernels`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

/// `MPSMatrixCopyOffsets`: source row and column, then destination row and column.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct CopyOffsets([u32; 4]);

pub(super) fn new_copies() -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MPSMatrixCopyDescriptor"));
    counted::track(object, |_| {});
    counted::autorelease(object)
}

pub(super) extern "C" fn init_copy_count(this: Id, _: Sel, _device: Id, count: usize) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    COPIES.set(this, vec![(0, 0, [0; 4]); count]);
    this
}

pub(super) extern "C" fn set_copy(this: Id, _: Sel, index: usize, source: Id, destination: Id, offsets: CopyOffsets) {
    COPIES.with(this, |copies| {
        if let Some(copy) = copies.get_mut(index) {
            *copy = (source, destination, offsets.0);
        }
    });
}

pub(super) extern "C" fn one_copy(_: Class, _: Sel, source: Id, destination: Id, offsets: CopyOffsets) -> Id {
    let made = new_copies();
    COPIES.set(made, vec![(source, destination, offsets.0)]);
    made
}

/// Each source goes to its destination, all with the offsets one vector of the list gives.
pub(super) extern "C" fn init_copies_listed(
    this: Id,
    _: Sel,
    sources: Id,
    destinations: Id,
    _offsets: Id,
    _offset: usize,
) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    let destinations = collections::array_items(destinations);
    let copies = collections::array_items(sources)
        .into_iter()
        .zip(destinations)
        .map(|(source, destination)| (source, destination, [0; 4]))
        .collect();
    COPIES.set(this, copies);
    this
}

pub(super) extern "C" fn init_copy(
    this: Id,
    _: Sel,
    device: Id,
    rows: usize,
    columns: usize,
    sources_turned: u8,
    destinations_turned: u8,
) -> Id {
    start(this, device);
    keep_settings(this, |settings| {
        settings.sizes = [rows, columns, 0];
        settings.flags = [sources_turned != 0, destinations_turned != 0, false, false];
    });
    this
}

pub(super) fn record_copy(this: Id, command_buffer: Id, descriptor: Id, permutes: [(Option<Table>, usize); 2]) {
    let found = settings(this);
    let list: Vec<(Table, Table, [u32; 4])> = COPIES
        .read(descriptor, Clone::clone)
        .unwrap_or_default()
        .into_iter()
        .filter(|&(source, destination, _)| source != 0 && destination != 0)
        .map(|(source, destination, offsets)| (Table::of_matrix(source), Table::of_matrix(destination), offsets))
        .collect();
    let mut reads: Vec<Id> = list.iter().map(|copy| copy.0.buffer).collect();
    reads.extend(
        permutes
            .iter()
            .filter_map(|permute| permute.0.map(|table| table.buffer)),
    );
    let writes: Vec<Id> = list.iter().map(|copy| copy.1.buffer).collect();
    states::record(command_buffer, &reads, &writes, &[], move || {
        let [rows, columns, _] = found.sizes;
        let orders = permutes.map(|(table, first)| {
            table.map(|table| {
                let mut values = table.read(0);
                values.drain(..first.min(values.len()));
                values
            })
        });
        for (source, destination, offsets) in &list {
            let [from_row, from_column, to_row, to_column] = offsets.map(|offset| offset as usize);
            let origin = MetalOrigin {
                x: from_row,
                y: from_column,
                z: 0,
            };
            let read = Read::new(source, 0, origin);
            let pick = |order: &Option<Vec<f32>>, index: usize| {
                order
                    .as_ref()
                    .and_then(|order| order.get(index))
                    .map_or(index, |&at| at as usize)
            };
            let (out_rows, out_columns) = if found.flags[1] {
                (columns, rows)
            } else {
                (rows, columns)
            };
            let values: Vec<f32> = (0..out_rows * out_columns)
                .map(|place| {
                    let (mut row, mut column) = (place / out_columns, place % out_columns);
                    if found.flags[1] {
                        std::mem::swap(&mut row, &mut column);
                    }
                    let (row, column) = (pick(&orders[0], row), pick(&orders[1], column));
                    if found.flags[0] {
                        read.at(column, row)
                    } else {
                        read.at(row, column)
                    }
                })
                .collect();
            destination.write_block(0, to_row, to_column, &values, out_rows, out_columns);
        }
    });
}

pub(super) extern "C" fn run_copy(this: Id, _: Sel, command_buffer: Id, descriptor: Id) {
    record_copy(this, command_buffer, descriptor, [(None, 0), (None, 0)]);
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn run_permuted_copy(
    this: Id,
    _: Sel,
    command_buffer: Id,
    descriptor: Id,
    rows: Id,
    first_row: usize,
    columns: Id,
    first_column: usize,
) {
    let permutes = [(vector_table(rows), first_row), (vector_table(columns), first_column)];
    record_copy(this, command_buffer, descriptor, permutes);
}

pub(super) fn distribution(kind: usize, settings: &[(&'static str, f32)]) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MPSMatrixRandomDistributionDescriptor"));
    counted::track(object, |_| {});
    property_set(object, "distributionType", kind as u64);
    for &(key, value) in settings {
        set_real(object, key, value);
    }
    counted::autorelease(object)
}

pub(super) extern "C" fn default_distribution(_: Class, _: Sel) -> Id {
    distribution(UNIFORM, &[])
}

pub(super) extern "C" fn uniform(_: Class, _: Sel, least: f32, most: f32) -> Id {
    distribution(UNIFORM, &[("minimum", least), ("maximum", most)])
}

pub(super) extern "C" fn normal(_: Class, _: Sel, mean: f32, deviation: f32) -> Id {
    distribution(
        NORMAL,
        &[
            ("mean", mean),
            ("standardDeviation", deviation),
            ("minimum", f32::MIN),
            ("maximum", f32::MAX),
        ],
    )
}

pub(super) extern "C" fn bounded_normal(_: Class, _: Sel, mean: f32, deviation: f32, least: f32, most: f32) -> Id {
    distribution(
        NORMAL,
        &[
            ("mean", mean),
            ("standardDeviation", deviation),
            ("minimum", least),
            ("maximum", most),
        ],
    )
}

/// One block of Philox 4x32-10 (Salmon and others, "Parallel random numbers: as easy as 1, 2, 3").
pub(super) fn philox(mut counter: [u32; 4], mut key: [u32; 2]) -> [u32; 4] {
    for _ in 0..10 {
        let first = u64::from(0xD251_1F53u32) * u64::from(counter[0]);
        let second = u64::from(0xCD9E_8D57u32) * u64::from(counter[2]);
        counter = [
            (second >> 32) as u32 ^ counter[1] ^ key[0],
            second as u32,
            (first >> 32) as u32 ^ counter[3] ^ key[1],
            first as u32,
        ];
        key = [key[0].wrapping_add(0x9E37_79B9), key[1].wrapping_add(0xBB67_AE85)];
    }
    counter
}

/// The kind, the limits and the shape of the numbers a random kernel draws.
#[derive(Clone, Copy)]
pub(super) struct Draw {
    pub(super) seed: u64,
    pub(super) kind: usize,
    pub(super) least: f32,
    pub(super) most: f32,
    pub(super) mean: f32,
    pub(super) deviation: f32,
}

impl Draw {
    /// The numbers from place `first` of the stream.
    pub(super) fn values(&self, first: u64, count: usize) -> Vec<f32> {
        let key = [self.seed as u32, (self.seed >> 32) as u32];
        (first..first + count as u64)
            .map(|place| {
                let block = philox([(place / 2) as u32, ((place / 2) >> 32) as u32, 0, 0], key);
                let pair = (place % 2) as usize * 2;
                // Two numbers in [0, 1) with 24 bits each.
                let [one, two] = [block[pair], block[pair + 1]].map(|bits| (bits >> 8) as f32 / 16_777_216.0);
                if self.kind == NORMAL {
                    let radius = (-2.0 * (1.0 - one).ln()).sqrt();
                    let value = radius * (std::f32::consts::TAU * two).cos();
                    (self.mean + self.deviation * value).clamp(self.least, self.most.max(self.least))
                } else {
                    self.least + one * (self.most - self.least)
                }
            })
            .collect()
    }
}

pub(super) static DRAWS: PerObject<(u64, u64)> = PerObject::new();

pub(super) extern "C" fn init_random(
    this: Id,
    _: Sel,
    device: Id,
    _data_type: usize,
    seed: usize,
    descriptor: Id,
) -> Id {
    start(this, device);
    DRAWS.set(this, (seed as u64, 0));
    if descriptor != 0 {
        property_set(
            this,
            "distributionType",
            whole(descriptor, "distributionType", UNIFORM) as u64,
        );
        for (key, usual) in [
            ("minimum", 0.0),
            ("maximum", 1.0),
            ("mean", 0.0),
            ("standardDeviation", 1.0),
        ] {
            set_real(this, key, real(descriptor, key, usual));
        }
    }
    this
}

/// Fills the matrices of a table with the next numbers of the kernel's stream.
pub(super) fn fill_random(this: Id, command_buffer: Id, table: Table) {
    let count = table.matrices * table.rows * table.columns;
    let (seed, first) = DRAWS.with(this, |(seed, used)| {
        let first = *used;
        *used += count as u64;
        (*seed, first)
    });
    let draw = Draw {
        seed,
        kind: whole(this, "distributionType", UNIFORM),
        least: real(this, "minimum", 0.0),
        most: real(this, "maximum", 1.0),
        mean: real(this, "mean", 0.0),
        deviation: real(this, "standardDeviation", 1.0),
    };
    states::record(command_buffer, &[], &[table.buffer], &[], move || {
        let length = table.rows * table.columns;
        for matrix in 0..table.matrices {
            table.write(matrix, &draw.values(first + (matrix * length) as u64, length));
        }
    });
}

pub(super) extern "C" fn random_matrix(this: Id, _: Sel, command_buffer: Id, matrix: Id) {
    fill_random(this, command_buffer, Table::of_matrix(matrix));
}

pub(super) extern "C" fn random_vector(this: Id, _: Sel, command_buffer: Id, vector: Id) {
    fill_random(this, command_buffer, Table::of_vector(vector));
}
