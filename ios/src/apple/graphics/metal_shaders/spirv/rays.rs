//! Metal's `intersection_query` and `intersector` as `SPV_KHR_ray_query`.
//!
//! Used by `calls`. Uses `translator`. An acceleration structure argument is its device address.
//! AIR passes an intersector's settings as nine numbers and then yes-or-no values: the winding
//! that faces front, the triangle cull, one unused, the opacity cull, the forced opacity, the kinds
//! of geometry, two curve settings and one more; the last yes-or-no is "accept any".
//!
//! Main parts, in order: `ray_builtin`, the ray's flags, the query's steps and answers, `intersect`.

use super::opcodes::{capability, op};
use super::translator::Translator;
use super::SpirvNeeds;
use crate::apple::graphics::metal_shaders::bitcode_model::AirType;

const CANDIDATE: u32 = 0;
const COMMITTED: u32 = 1;

const FLAG_OPAQUE: u32 = 0x1;
const FLAG_NO_OPAQUE: u32 = 0x2;
const FLAG_FIRST_HIT: u32 = 0x4;
const FLAG_CULL_BACK: u32 = 0x10;
const FLAG_CULL_FRONT: u32 = 0x20;
const FLAG_CULL_OPAQUE: u32 = 0x40;
const FLAG_CULL_NO_OPAQUE: u32 = 0x80;
const FLAG_SKIP_TRIANGLES: u32 = 0x100;
const FLAG_SKIP_BOXES: u32 = 0x200;

/// Metal's `geometry_type` bits.
const GEOMETRY_TRIANGLE: i64 = 1;
const GEOMETRY_BOX: i64 = 2;
/// How many numbers the settings are.
const SETTINGS: usize = 9;

/// The parts of a ray and how it is to be traced, by AIR value ids.
struct Ray<'a> {
    origin: usize,
    direction: usize,
    near: usize,
    far: usize,
    structure: usize,
    mask: Option<usize>,
    settings: &'a [usize],
    accept_any: Option<usize>,
}

impl Translator<'_> {
    pub(super) fn ray_builtin(&mut self, result: Option<usize>, name: &str, arguments: &[usize]) -> Result<(), String> {
        let head = name.split('.').next().unwrap_or(name);
        let instancing = name.contains(".instancing");
        if name.contains("curve") || name.contains("motion") {
            return Err(format!("'air.{name}': curves and motion are not supported"));
        }
        if head == "get_null_intersection_function_table" {
            return self.ray_nothing(result);
        }
        if head.ends_with("intersection_function_table") {
            // A table of intersection functions is laid out as one of visible functions.
            return self.table_builtin(result, head, arguments);
        }
        self.builder.capability(capability::RAY_QUERY);
        self.needs.insert(SpirvNeeds::RAY_QUERY);
        if head == "intersect" {
            return self.intersect(result, name, instancing, arguments);
        }
        if head == "allocate_intersection_query" {
            let kind = self.builder.type_ray_query();
            let variable = self.builder.local(kind);
            if let Some(result) = result {
                self.queries.insert(result, variable);
                self.ray_nothing(Some(result))?;
            }
            return Ok(());
        }
        let query = arguments
            .first()
            .and_then(|query| self.queries.get(query))
            .copied()
            .ok_or_else(|| format!("'air.{name}' on a query the translator cannot follow"))?;
        match head {
            "reset_intersection_query" => {
                let rest = &arguments[1..];
                let fixed = 5 + usize::from(instancing);
                if rest.len() < fixed + SETTINGS + 1 {
                    return Err(format!("'air.{name}' has too few arguments"));
                }
                let ray = Ray {
                    origin: rest[0],
                    direction: rest[1],
                    near: rest[2],
                    far: rest[3],
                    structure: rest[4],
                    mask: instancing.then(|| rest[5]),
                    settings: &rest[fixed..fixed + SETTINGS],
                    accept_any: rest.last().copied(),
                };
                self.start_query(query, &ray)
            }
            "next_intersection_query" => {
                let boolean = self.builder.type_bool();
                let going = self.builder.value(op::RAY_QUERY_PROCEED, boolean, &[query]);
                if let Some(result) = result {
                    self.define(result, going);
                }
                Ok(())
            }
            "abort_intersection_query" => {
                self.builder.effect(op::RAY_QUERY_TERMINATE, &[query]);
                Ok(())
            }
            "deallocate_intersection_query" => Ok(()),
            "commit_triangle_intersection_intersection_query" => {
                self.builder.effect(op::RAY_QUERY_CONFIRM_INTERSECTION, &[query]);
                Ok(())
            }
            "commit_bounding_box_intersection_intersection_query" => {
                let &distance = arguments.get(1).ok_or("a hit without a distance")?;
                let distance = self.value(distance)?;
                self.builder
                    .effect(op::RAY_QUERY_GENERATE_INTERSECTION, &[query, distance]);
                Ok(())
            }
            _ => {
                let Some(result) = result else {
                    return Ok(());
                };
                let value = self.query_answer(query, head, result)?;
                self.define(result, value);
                Ok(())
            }
        }
    }

    fn ray_nothing(&mut self, result: Option<usize>) -> Result<(), String> {
        if let Some(result) = result {
            let kind = self.air_type(result)?;
            let type_id = self.value_type_of(kind)?;
            let value = self.zero(type_id);
            self.define(result, value);
        }
        Ok(())
    }

    /// Flag bits for one setting: known now, or chosen as the shader runs.
    fn setting_flags(&mut self, setting: usize, choices: &[(i64, u32)]) -> Result<u32, String> {
        let word = self.builder.type_u32();
        if let Some(known) = self.constant_integer(setting) {
            let bits = choices
                .iter()
                .find(|&&(value, _)| value == known)
                .map_or(0, |&(_, bits)| bits);
            return Ok(self.builder.constant_u32(bits));
        }
        let given = self.index_value(setting)?;
        let boolean = self.builder.type_bool();
        let mut flags = self.builder.constant_u32(0);
        for &(value, bits) in choices {
            let value = self.builder.constant_u32(value as u32);
            let is = self.builder.value(op::INTEGER_EQUAL, boolean, &[given, value]);
            let bits = self.builder.constant_u32(bits);
            flags = self.builder.value(op::SELECT, word, &[is, bits, flags]);
        }
        Ok(flags)
    }

    fn ray_flags(&mut self, ray: &Ray<'_>) -> Result<u32, String> {
        let word = self.builder.type_u32();
        let settings = ray.settings;
        // A counter-clockwise front swaps which side each cull means.
        let turned = self.constant_integer(settings[0]) == Some(1);
        let (front, back) = match turned {
            true => (FLAG_CULL_BACK, FLAG_CULL_FRONT),
            false => (FLAG_CULL_FRONT, FLAG_CULL_BACK),
        };
        let mut parts = vec![
            self.setting_flags(settings[1], &[(1, front), (2, back)])?,
            self.setting_flags(settings[3], &[(1, FLAG_CULL_OPAQUE), (2, FLAG_CULL_NO_OPAQUE)])?,
            self.setting_flags(settings[4], &[(1, FLAG_OPAQUE), (2, FLAG_NO_OPAQUE)])?,
        ];
        if let Some(kinds) = self.constant_integer(settings[5]) {
            let mut skipped = 0;
            if kinds & GEOMETRY_TRIANGLE == 0 {
                skipped |= FLAG_SKIP_TRIANGLES;
            }
            if kinds & GEOMETRY_BOX == 0 {
                skipped |= FLAG_SKIP_BOXES;
            }
            // Skipping a kind is a feature of its own; boxes are never hit without being asked.
            if skipped & FLAG_SKIP_TRIANGLES != 0 {
                self.builder.capability(capability::RAY_TRAVERSAL_PRIMITIVE_CULLING);
                self.needs.insert(SpirvNeeds::RAY_CULLING);
                parts.push(self.builder.constant_u32(skipped));
            }
        }
        if let Some(accept) = ray.accept_any {
            let flags = match self.constant_integer(accept) {
                Some(known) => self.builder.constant_u32(if known != 0 { FLAG_FIRST_HIT } else { 0 }),
                None => {
                    let accept = self.value(accept)?;
                    let (yes, no) = (self.builder.constant_u32(FLAG_FIRST_HIT), self.builder.constant_u32(0));
                    self.builder.value(op::SELECT, word, &[accept, yes, no])
                }
            };
            parts.push(flags);
        }
        let mut flags = parts[0];
        for &part in &parts[1..] {
            flags = self.builder.value(op::BITWISE_OR, word, &[flags, part]);
        }
        Ok(flags)
    }

    fn start_query(&mut self, query: u32, ray: &Ray<'_>) -> Result<(), String> {
        let flags = self.ray_flags(ray)?;
        let address = self.value(ray.structure)?;
        let kind = self.builder.type_acceleration_structure();
        let structure = self
            .builder
            .value(op::CONVERT_UNSIGNED_TO_ACCELERATION_STRUCTURE, kind, &[address]);
        let mask = match ray.mask {
            Some(mask) => self.index_value(mask)?,
            None => self.builder.constant_u32(0xFF),
        };
        let origin = self.value(ray.origin)?;
        let direction = self.value(ray.direction)?;
        let near = self.value(ray.near)?;
        let far = self.value(ray.far)?;
        self.builder.effect(
            op::RAY_QUERY_INITIALIZE,
            &[query, structure, flags, mask, origin, near, direction, far],
        );
        Ok(())
    }

    /// One `get_…` or `is_…` question of a query, as the type of `result`.
    fn query_answer(&mut self, query: u32, head: &str, result: usize) -> Result<u32, String> {
        let which = if head.contains("candidate") {
            CANDIDATE
        } else {
            COMMITTED
        };
        let which_id = self.builder.constant_u32(which);
        let type_index = self.air_type(result)?;
        let float = self.builder.type_f32();
        let word = self.builder.type_u32();
        let signed = self.builder.type_int(32, true);
        let boolean = self.builder.type_bool();
        let three = self.builder.type_vector(float, 3);
        let ask = |translator: &mut Self, code: u16, type_id: u32| {
            translator.builder.value(code, type_id, &[query, which_id])
        };
        let question = head.strip_suffix("_intersection_query").unwrap_or(head);
        Ok(match question {
            "get_candidate_intersection_type" => {
                // SPIR-V counts candidates from zero, Metal from triangle = 1.
                let found = ask(self, op::RAY_QUERY_GET_INTERSECTION_TYPE, word);
                let one = self.builder.constant_u32(1);
                self.builder.value(op::INTEGER_ADD, word, &[found, one])
            }
            "get_committed_intersection_type" => ask(self, op::RAY_QUERY_GET_INTERSECTION_TYPE, word),
            "get_candidate_triangle_distance" | "get_committed_distance" => {
                ask(self, op::RAY_QUERY_GET_INTERSECTION_DISTANCE, float)
            }
            "get_candidate_instance_id" | "get_committed_instance_id" => {
                let id = ask(self, op::RAY_QUERY_GET_INTERSECTION_INSTANCE_ID, signed);
                self.bitcast(word, id)
            }
            "get_candidate_user_instance_id" | "get_committed_user_instance_id" => {
                let id = ask(self, op::RAY_QUERY_GET_INTERSECTION_INSTANCE_CUSTOM_INDEX, signed);
                self.bitcast(word, id)
            }
            "get_candidate_geometry_id" | "get_committed_geometry_id" => {
                let id = ask(self, op::RAY_QUERY_GET_INTERSECTION_GEOMETRY_INDEX, signed);
                self.bitcast(word, id)
            }
            "get_candidate_primitive_id" | "get_committed_primitive_id" => {
                let id = ask(self, op::RAY_QUERY_GET_INTERSECTION_PRIMITIVE_INDEX, signed);
                self.bitcast(word, id)
            }
            "get_candidate_triangle_barycentric_coord" | "get_committed_triangle_barycentric_coord" => {
                let two = self.builder.type_vector(float, 2);
                ask(self, op::RAY_QUERY_GET_INTERSECTION_BARYCENTRICS, two)
            }
            "is_candidate_triangle_front_facing" | "is_committed_triangle_front_facing" => {
                ask(self, op::RAY_QUERY_GET_INTERSECTION_FRONT_FACE, boolean)
            }
            "is_candidate_non_opaque_bounding_box" => {
                let opaque =
                    self.builder
                        .value(op::RAY_QUERY_GET_INTERSECTION_CANDIDATE_AABB_OPAQUE, boolean, &[query]);
                self.builder.value(op::LOGICAL_NOT, boolean, &[opaque])
            }
            "get_candidate_ray_origin" | "get_committed_ray_origin" => {
                ask(self, op::RAY_QUERY_GET_INTERSECTION_OBJECT_RAY_ORIGIN, three)
            }
            "get_candidate_ray_direction" | "get_committed_ray_direction" => {
                ask(self, op::RAY_QUERY_GET_INTERSECTION_OBJECT_RAY_DIRECTION, three)
            }
            "get_world_space_ray_origin" => self.builder.value(op::RAY_QUERY_GET_WORLD_RAY_ORIGIN, three, &[query]),
            "get_world_space_ray_direction" => {
                self.builder
                    .value(op::RAY_QUERY_GET_WORLD_RAY_DIRECTION, three, &[query])
            }
            "get_ray_min_distance" => self
                .builder
                .value(op::RAY_QUERY_GET_RAY_LEAST_DISTANCE, float, &[query]),
            "get_candidate_object_to_world_transform"
            | "get_committed_object_to_world_transform"
            | "get_candidate_world_to_object_transform"
            | "get_committed_world_to_object_transform" => {
                let matrix = self.builder.type_matrix(three, 4);
                let code = if question.ends_with("object_to_world_transform") {
                    op::RAY_QUERY_GET_INTERSECTION_OBJECT_TO_WORLD
                } else {
                    op::RAY_QUERY_GET_INTERSECTION_WORLD_TO_OBJECT
                };
                let found = ask(self, code, matrix);
                let columns: Vec<u32> = (0..4).map(|column| self.extract(three, found, column)).collect();
                let type_id = self.value_type_of(type_index)?;
                self.construct(type_id, &columns)
            }
            _ => return Err(format!("'air.{head}' is not supported")),
        })
    }

    /// An intersector's one call: a query run to its end.
    fn intersect(
        &mut self,
        result: Option<usize>,
        name: &str,
        instancing: bool,
        arguments: &[usize],
    ) -> Result<(), String> {
        if name.contains("world_space_data") {
            return Err(format!("'air.{name}' is not supported"));
        }
        // Origin, direction, ends, structure, [mask], table, payload, its size, then settings.
        let fixed = 5 + usize::from(instancing) + 3;
        if arguments.len() < fixed + SETTINGS + 1 {
            return Err(format!("'air.{name}' has too few arguments"));
        }
        let ray = Ray {
            origin: arguments[0],
            direction: arguments[1],
            near: arguments[2],
            far: arguments[3],
            structure: arguments[4],
            mask: instancing.then(|| arguments[5]),
            settings: &arguments[fixed..fixed + SETTINGS],
            accept_any: arguments.last().copied(),
        };
        let kind = self.builder.type_ray_query();
        let query = self.builder.local(kind);
        self.start_query(query, &ray)?;
        self.run_query(query);
        let Some(result) = result else {
            return Ok(());
        };
        let type_index = self.air_type(result)?;
        let module = self.module;
        let AirType::Struct { fields, .. } = module.type_at(type_index) else {
            return Err("an intersection result of odd type".to_string());
        };
        let mut questions = vec![
            "get_committed_intersection_type",
            "get_committed_distance",
            "get_committed_primitive_id",
            "get_committed_geometry_id",
            "",
        ];
        if instancing {
            questions.extend(["get_committed_instance_id", "get_committed_user_instance_id"]);
        }
        if name.contains("triangle_data") {
            questions.extend([
                "get_committed_triangle_barycentric_coord",
                "is_committed_triangle_front_facing",
            ]);
        }
        let mut parts = Vec::with_capacity(fields.len());
        for (number, &field) in fields.iter().enumerate() {
            let type_id = self.value_type_of(field)?;
            let part = match questions.get(number) {
                Some(&question) if !question.is_empty() => self.answer_of(query, question, type_id)?,
                _ => self.zero(type_id),
            };
            parts.push(part);
        }
        let type_id = self.value_type_of(type_index)?;
        let value = self.construct(type_id, &parts);
        self.define(result, value);
        Ok(())
    }

    /// A committed answer as a value of `type_id`, for the members of an intersection result.
    fn answer_of(&mut self, query: u32, question: &str, type_id: u32) -> Result<u32, String> {
        let which = self.builder.constant_u32(COMMITTED);
        let signed = self.builder.type_int(32, true);
        let (code, asked) = match question {
            "get_committed_intersection_type" => (op::RAY_QUERY_GET_INTERSECTION_TYPE, self.builder.type_u32()),
            "get_committed_distance" => (op::RAY_QUERY_GET_INTERSECTION_DISTANCE, type_id),
            "get_committed_primitive_id" => (op::RAY_QUERY_GET_INTERSECTION_PRIMITIVE_INDEX, signed),
            "get_committed_geometry_id" => (op::RAY_QUERY_GET_INTERSECTION_GEOMETRY_INDEX, signed),
            "get_committed_instance_id" => (op::RAY_QUERY_GET_INTERSECTION_INSTANCE_ID, signed),
            "get_committed_user_instance_id" => (op::RAY_QUERY_GET_INTERSECTION_INSTANCE_CUSTOM_INDEX, signed),
            "get_committed_triangle_barycentric_coord" => (op::RAY_QUERY_GET_INTERSECTION_BARYCENTRICS, type_id),
            "is_committed_triangle_front_facing" => (op::RAY_QUERY_GET_INTERSECTION_FRONT_FACE, type_id),
            _ => return Err(format!("intersection answer '{question}' is not known")),
        };
        let value = self.builder.value(code, asked, &[query, which]);
        Ok(match asked == type_id {
            true => value,
            false => self.bitcast(type_id, value),
        })
    }

    /// `while (proceed) accept the triangle`: non-opaque triangles are hits without a function.
    fn run_query(&mut self, query: u32) {
        let boolean = self.builder.type_bool();
        let word = self.builder.type_u32();
        let (header, body, again, merge) = (
            self.builder.id(),
            self.builder.id(),
            self.builder.id(),
            self.builder.id(),
        );
        self.builder.branch(header);
        self.builder.label(header);
        self.builder.effect(op::LOOP_MERGE, &[merge, again, 0]);
        // The loop's header holds nothing but its branch, so the step onwards has its own block.
        let step = self.builder.id();
        self.builder.branch(step);
        self.builder.label(step);
        let going = self.builder.value(op::RAY_QUERY_PROCEED, boolean, &[query]);
        self.builder.terminate(op::BRANCH_CONDITIONAL, &[going, body, merge]);
        self.builder.label(body);
        let candidate = self.builder.constant_u32(CANDIDATE);
        let kind = self
            .builder
            .value(op::RAY_QUERY_GET_INTERSECTION_TYPE, word, &[query, candidate]);
        let triangle = self.builder.constant_u32(0);
        let is = self.builder.value(op::INTEGER_EQUAL, boolean, &[kind, triangle]);
        let (confirm, after) = (self.builder.id(), self.builder.id());
        self.builder.effect(op::SELECTION_MERGE, &[after, 0]);
        self.builder.terminate(op::BRANCH_CONDITIONAL, &[is, confirm, after]);
        self.builder.label(confirm);
        self.builder.effect(op::RAY_QUERY_CONFIRM_INTERSECTION, &[query]);
        self.builder.branch(after);
        self.builder.label(after);
        self.builder.branch(again);
        self.builder.label(again);
        self.builder.branch(header);
        self.builder.label(merge);
    }
}
