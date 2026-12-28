//! A texture's methods: sampling, gathering, reading, writing, sizes and atomics.
//!
//! Used by `calls`. Uses `value`, `convert` and `library`. The arguments go in the order AIR's
//! builtins take them, with every option given, so the writer reads a text's call as Apple's.
//!
//! Main parts, in order: `texture_method`, the options of a lookup, `sample` and `gather`,
//! `read` and `write`, size queries, then atomics.

use super::super::msl_types::MslExpression;
use super::convert::builtin_type;
use super::library::float_suffix;
use super::resolve::plain_name;
use super::types::{Access, Scalar, TextureKind, TextureType, Type};
use super::value::{Lowerer, Operand, Value};

/// What the options of a lookup ask for.
#[derive(Default)]
struct Options {
    level: Option<Value>,
    bias: Option<Value>,
    gradients: Option<(Value, Value)>,
    least: Option<Value>,
}

fn is_option(expression: &MslExpression) -> bool {
    let MslExpression::Call { callee, .. } = expression else {
        return false;
    };
    matches!(
        plain_name(callee),
        "level" | "bias" | "gradient2d" | "gradient3d" | "gradientcube" | "min_lod_clamp"
    )
}

/// The channel `component::y` names.
fn component_named(expression: &MslExpression) -> Option<i64> {
    let MslExpression::Ident(name) = expression else {
        return None;
    };
    let letter = plain_name(name).strip_prefix("component::")?;
    ["x", "y", "z", "w"]
        .iter()
        .position(|&known| known == letter)
        .map(|at| at as i64)
}

impl Lowerer<'_> {
    /// Whether a gather's argument names a channel, not an offset.
    pub(super) fn is_channel(&self, expression: &MslExpression) -> bool {
        if component_named(expression).is_some() {
            return true;
        }
        let MslExpression::Ident(name) = expression else {
            return false;
        };
        let kind = match self.find(name) {
            Some(Operand::Place(place)) => &place.kind,
            Some(Operand::Value(value)) => &value.kind,
            None => return false,
        };
        matches!(kind, Type::Scalar(_))
    }

    pub(super) fn texture_method(
        &mut self,
        texture: Value,
        kind: &TextureType,
        method: &str,
        written: &[MslExpression],
    ) -> Result<Operand, String> {
        let value = match method {
            "sample" => self.sample(&texture, kind, written, false)?,
            "sample_compare" => self.sample(&texture, kind, written, true)?,
            "gather" => self.gather_texels(&texture, kind, written, false)?,
            "gather_compare" => self.gather_texels(&texture, kind, written, true)?,
            "read" => self.read_texels(&texture, kind, written)?,
            "write" => self.write_texels(&texture, kind, written)?,
            "fence" => {
                let call = format!("air.fence_{}", texture_name(kind));
                self.body.call(None, &call, vec![texture.id]);
                Value::new(0, Type::Void)
            }
            _ if method.starts_with("get_") => self.texture_question(&texture, kind, method, written)?,
            _ if method.starts_with("atomic_") => self.texture_atomic(&texture, kind, method, written)?,
            other => return Err(format!("a texture's '{other}' is not supported")),
        };
        Ok(Operand::Value(value))
    }

    /// An argument of a lookup, converted to `kind`.
    fn given(&mut self, written: &MslExpression, kind: Type) -> Result<Value, String> {
        self.initial(written, &kind)
    }

    fn sampler_value(&mut self, written: Option<&MslExpression>) -> Result<Value, String> {
        let value = self.value_of(written.ok_or("a sampler is wanted")?)?;
        match value.kind {
            Type::Sampler => Ok(value),
            other => Err(format!("a '{}' where a sampler is wanted", other.metal_name())),
        }
    }

    /// The place to look at, and the layer of an array of textures.
    fn place_looked_at(
        &mut self,
        kind: &TextureType,
        rest: &mut std::slice::Iter<MslExpression>,
    ) -> Result<Vec<usize>, String> {
        let coordinate = rest.next().ok_or("a coordinate is wanted")?;
        let coordinate = self.given(coordinate, Type::vector(Scalar::Float, kind.kind.coordinates()))?;
        let mut arguments = vec![coordinate.id];
        if kind.kind.arrayed() {
            let layer = rest.next().ok_or("a layer is wanted")?;
            arguments.push(self.given(layer, Type::Scalar(Scalar::Uint))?.id);
        }
        Ok(arguments)
    }

    fn read_options(
        &mut self,
        kind: &TextureType,
        rest: &mut std::slice::Iter<MslExpression>,
    ) -> Result<Options, String> {
        let mut options = Options::default();
        while let Some(next) = rest.as_slice().first().filter(|next| is_option(next)) {
            rest.next();
            let MslExpression::Call { callee, arguments, .. } = next else {
                continue;
            };
            let float = Type::Scalar(Scalar::Float);
            let first = arguments.first().ok_or("an option without a value")?;
            match plain_name(callee) {
                "level" => options.level = Some(self.given(first, float)?),
                "bias" => options.bias = Some(self.given(first, float)?),
                "min_lod_clamp" => options.least = Some(self.given(first, float)?),
                _ => {
                    let gradient = Type::vector(Scalar::Float, kind.kind.coordinates());
                    let second = arguments.get(1).ok_or("a gradient has two directions")?;
                    let across = self.given(first, gradient.clone())?;
                    let down = self.given(second, gradient)?;
                    options.gradients = Some((across, down));
                }
            }
        }
        Ok(options)
    }

    /// The offset's flag and value, which every kind but a cube has.
    fn offset_arguments(
        &mut self,
        kind: &TextureType,
        written: Option<&MslExpression>,
        arguments: &mut Vec<usize>,
    ) -> Result<(), String> {
        if matches!(kind.kind, TextureKind::Cube | TextureKind::CubeArray) {
            return Ok(());
        }
        let wanted = Type::vector(Scalar::Int, kind.kind.coordinates());
        let offset = match written {
            Some(written) => self.given(written, wanted)?,
            None => {
                let type_index = self.builder.value_type(&wanted);
                Value::new(self.builder.zero(type_index), wanted)
            }
        };
        arguments.push(self.builder.truth(true));
        arguments.push(offset.id);
        Ok(())
    }

    /// The type one lookup gives: four numbers, or one of a depth texture.
    fn texel_type(kind: &TextureType) -> Type {
        match kind.depth {
            true => Type::Scalar(kind.texel),
            false => Type::Vector(kind.texel, 4),
        }
    }

    fn start(&mut self, texture: &Value, kind: &TextureType, sampler: &Value) -> Vec<usize> {
        let mut arguments = vec![texture.id, sampler.id];
        if kind.depth {
            arguments.push(self.builder.int(1));
        }
        arguments
    }

    fn sample(
        &mut self,
        texture: &Value,
        kind: &TextureType,
        written: &[MslExpression],
        compares: bool,
    ) -> Result<Value, String> {
        let mut rest = written.iter();
        let sampler = self.sampler_value(rest.next())?;
        let mut arguments = self.start(texture, kind, &sampler);
        arguments.extend(self.place_looked_at(kind, &mut rest)?);
        if compares {
            let reference = rest.next().ok_or("a value to compare with is wanted")?;
            arguments.push(self.given(reference, Type::Scalar(Scalar::Float))?.id);
        }
        let options = self.read_options(kind, &mut rest)?;
        let zero = self.builder.float(0.0);
        let least = options.least.as_ref().map_or(zero, |value| value.id);
        if let Some((across, down)) = &options.gradients {
            arguments.extend([across.id, down.id, least]);
        }
        self.offset_arguments(kind, rest.next(), &mut arguments)?;
        if options.gradients.is_none() {
            let explicit = self.builder.truth(options.level.is_some());
            let level = options.level.or(options.bias).map_or(zero, |value| value.id);
            arguments.extend([explicit, level, least]);
        }
        arguments.push(self.builder.int(0));
        let result = match compares {
            true => Type::Scalar(Scalar::Float),
            false => Self::texel_type(kind),
        };
        let compare = if compares { "compare_" } else { "" };
        let gradient = if options.gradients.is_some() { "_grad" } else { "" };
        let call = format!(
            "air.sample_{compare}{}{gradient}.{}",
            texture_name(kind),
            suffix_of(&result)
        );
        let type_index = self.builder.value_type(&result);
        let id = self.body.call(Some(type_index), &call, arguments).unwrap_or_default();
        Ok(Value::new(id, result))
    }

    fn gather_texels(
        &mut self,
        texture: &Value,
        kind: &TextureType,
        written: &[MslExpression],
        compares: bool,
    ) -> Result<Value, String> {
        let mut rest = written.iter();
        let sampler = self.sampler_value(rest.next())?;
        let mut arguments = self.start(texture, kind, &sampler);
        arguments.extend(self.place_looked_at(kind, &mut rest)?);
        if compares {
            let reference = rest.next().ok_or("a value to compare with is wanted")?;
            arguments.push(self.given(reference, Type::Scalar(Scalar::Float))?.id);
        }
        let offset = rest.as_slice().first().filter(|next| !self.is_channel(next));
        if offset.is_some() {
            rest.next();
        }
        self.offset_arguments(kind, offset, &mut arguments)?;
        if !kind.depth {
            let channel = match rest.next() {
                Some(written) => match component_named(written) {
                    Some(channel) => self.builder.int(channel),
                    None => self.given(written, Type::Scalar(Scalar::Int))?.id,
                },
                None => self.builder.int(0),
            };
            arguments.push(channel);
        }
        let result = Type::Vector(kind.texel, 4);
        let call = format!(
            "air.gather_{}{}.{}",
            if compares { "compare_" } else { "" },
            texture_name(kind),
            match kind.depth {
                true => float_suffix(kind.texel, 1),
                false => suffix_of(&result),
            }
        );
        let type_index = self.builder.value_type(&result);
        let id = self.body.call(Some(type_index), &call, arguments).unwrap_or_default();
        Ok(Value::new(id, result))
    }

    /// The texel's place in whole numbers: coordinate, a cube's face, an array's layer.
    fn texel_place(
        &mut self,
        kind: &TextureType,
        rest: &mut std::slice::Iter<MslExpression>,
    ) -> Result<Vec<usize>, String> {
        let coordinates = match kind.kind {
            TextureKind::Cube | TextureKind::CubeArray => 2,
            other => other.coordinates(),
        };
        let coordinate = rest.next().ok_or("a coordinate is wanted")?;
        let value = self.value_of(coordinate)?;
        let scalar = match value.kind.numbers() {
            Some((Scalar::Ushort | Scalar::Short, _)) => Scalar::Ushort,
            _ => Scalar::Uint,
        };
        let value = self.convert(value, &Type::vector(scalar, coordinates))?;
        let value = self.convert(value, &Type::vector(Scalar::Uint, coordinates))?;
        let mut arguments = vec![value.id];
        let cube = matches!(kind.kind, TextureKind::Cube | TextureKind::CubeArray);
        for _ in 0..u32::from(cube) + u32::from(kind.kind.arrayed()) {
            let next = rest.next().ok_or("a face or layer is wanted")?;
            arguments.push(self.given(next, Type::Scalar(Scalar::Uint))?.id);
        }
        Ok(arguments)
    }

    fn read_texels(&mut self, texture: &Value, kind: &TextureType, written: &[MslExpression]) -> Result<Value, String> {
        let mut rest = written.iter();
        let mut arguments = vec![texture.id];
        if kind.depth {
            arguments.push(self.builder.int(1));
        }
        arguments.extend(self.texel_place(kind, &mut rest)?);
        if kind.kind.multisampled() {
            let sample = rest.next().ok_or("a sample is wanted")?;
            arguments.push(self.given(sample, Type::Scalar(Scalar::Uint))?.id);
        } else if kind.kind != TextureKind::Buffer {
            let level = match rest.next() {
                Some(level) => self.given(level, Type::Scalar(Scalar::Uint))?.id,
                None => self.builder.int(0),
            };
            arguments.push(level);
        }
        arguments.push(self.builder.int(access_code(kind.access)));
        let result = Self::texel_type(kind);
        let call = format!("air.read_{}.{}", texture_name(kind), suffix_of(&result));
        let type_index = self.builder.value_type(&result);
        let id = self.body.call(Some(type_index), &call, arguments).unwrap_or_default();
        Ok(Value::new(id, result))
    }

    fn write_texels(
        &mut self,
        texture: &Value,
        kind: &TextureType,
        written: &[MslExpression],
    ) -> Result<Value, String> {
        let (color, place) = written.split_first().ok_or("nothing to write")?;
        let texel = Type::Vector(kind.texel, 4);
        let color = self.given(color, texel.clone())?;
        let mut rest = place.iter();
        let mut arguments = vec![texture.id];
        arguments.extend(self.texel_place(kind, &mut rest)?);
        arguments.push(color.id);
        if let Some(level) = rest.next() {
            arguments.push(self.given(level, Type::Scalar(Scalar::Uint))?.id);
        }
        arguments.push(self.builder.int(access_code(kind.access)));
        let call = format!("air.write_{}.{}", texture_name(kind), suffix_of(&texel));
        self.body.call(None, &call, arguments);
        Ok(Value::new(0, Type::Void))
    }

    fn texture_question(
        &mut self,
        texture: &Value,
        kind: &TextureType,
        method: &str,
        written: &[MslExpression],
    ) -> Result<Value, String> {
        let mut arguments = vec![texture.id];
        if matches!(method, "get_width" | "get_height" | "get_depth") {
            let level = match written.first() {
                Some(level) => self.given(level, Type::Scalar(Scalar::Uint))?.id,
                None => self.builder.int(0),
            };
            arguments.push(level);
        }
        let call = format!("air.{method}_{}", texture_name(kind));
        let result = Type::Scalar(Scalar::Uint);
        let type_index = self.builder.value_type(&result);
        let id = self.body.call(Some(type_index), &call, arguments).unwrap_or_default();
        Ok(Value::new(id, result))
    }

    /// `atomic_fetch_add(place, value)` and its kin, on textures of whole numbers.
    fn texture_atomic(
        &mut self,
        texture: &Value,
        kind: &TextureType,
        method: &str,
        written: &[MslExpression],
    ) -> Result<Value, String> {
        let operation = method.trim_end_matches("_explicit");
        let mut rest = written.iter();
        let mut arguments = vec![texture.id];
        arguments.extend(self.texel_place(kind, &mut rest)?);
        let four = Type::Vector(kind.texel, 4);
        let mut result = four.clone();
        match operation {
            "atomic_load" => {}
            "atomic_compare_exchange_weak" => {
                let expected = rest.next().ok_or("the expected value is wanted")?;
                let expected = self.value_of(expected)?;
                let wanted = rest.next().ok_or("a new value is wanted")?;
                let wanted = self.given(wanted, four.clone())?;
                arguments.extend([expected.id, wanted.id]);
                result = Type::Scalar(Scalar::Bool);
            }
            _ => {
                let value = rest.next().ok_or("a value is wanted")?;
                arguments.push(self.given(value, four.clone())?.id);
            }
        }
        arguments.push(self.builder.int(0));
        let call = format!(
            "air.{operation}_explicit_{}.{}",
            texture_name(kind),
            builtin_type(kind.texel, 4)
        );
        if operation == "atomic_store" {
            self.body.call(None, &call, arguments);
            return Ok(Value::new(0, Type::Void));
        }
        let type_index = self.builder.value_type(&result);
        let id = self.body.call(Some(type_index), &call, arguments).unwrap_or_default();
        Ok(Value::new(id, result))
    }
}

/// The part of a builtin's name that says the texture's family and shape.
fn texture_name(kind: &TextureType) -> String {
    let family = if kind.depth { "depth" } else { "texture" };
    format!("{family}_{}", kind.kind.builtin_name())
}

fn suffix_of(result: &Type) -> String {
    match result.numbers() {
        Some((scalar, count)) if scalar.is_float() => float_suffix(scalar, count),
        Some((scalar, count)) => builtin_type(scalar, count),
        None => String::new(),
    }
}

fn access_code(access: Access) -> i64 {
    match access {
        Access::Sample => 0,
        Access::Write => 2,
        Access::Read => 1,
        Access::ReadWrite => 3,
    }
}
