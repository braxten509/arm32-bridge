//! Parsing of MSL `[[...]]` attributes, including indices given by named constants.
//!
//! Used by `msl_parser.rs` after field, parameter and function declarations. Uses `msl_lexer`,
//! `msl_parser`'s cursor and `msl_types`.
//!
//! Main parts, in order: `parse_attributes`, then index evaluation and name decoding.

use super::msl_lexer::TokenKind;
use super::msl_parser::Parser;
use super::msl_types::MslAttribute;

/// The attributes whose arguments are kept as written, beside what they are read as.
const DETAILED: &[&str] = &["function_constant", "threadgroup", "depth"];

impl Parser<'_> {
    pub(super) fn parse_attributes(&mut self) -> Result<Vec<MslAttribute>, String> {
        let mut attributes = Vec::new();
        while matches!(self.peek().kind, TokenKind::LBracket) && matches!(self.peek_at(1).kind, TokenKind::LBracket) {
            self.advance();
            self.advance();
            while !self.at_eof() {
                if matches!(self.peek().kind, TokenKind::RBracket)
                    && matches!(self.peek_at(1).kind, TokenKind::RBracket)
                {
                    self.advance();
                    self.advance();
                    break;
                }
                let attribute_name = self.expect_ident()?;
                let argument = if self.eat(&TokenKind::LParen) {
                    let mut text = String::new();
                    let mut depth = 1usize;
                    while !self.at_eof() && depth > 0 {
                        match self.advance().kind.clone() {
                            TokenKind::LParen => {
                                depth += 1;
                                text.push('(');
                            }
                            TokenKind::RParen => {
                                depth -= 1;
                                if depth > 0 {
                                    text.push(')');
                                }
                            }
                            TokenKind::Ident(word) | TokenKind::IntLiteral(word) | TokenKind::FloatLiteral(word) => {
                                text.push_str(&word);
                            }
                            TokenKind::Comma => text.push(','),
                            TokenKind::Plus => text.push('+'),
                            TokenKind::LBracket => text.push('['),
                            TokenKind::RBracket => text.push(']'),
                            TokenKind::ColonColon => text.push_str("::"),
                            _ => {}
                        }
                    }
                    Some(text)
                } else {
                    None
                };
                attributes.push(self.decode_attribute(&attribute_name, argument.as_deref())?);
                let kept = DETAILED.iter().find(|name| **name == attribute_name);
                if let (Some(name), Some(argument)) = (kept, argument) {
                    attributes.push(MslAttribute::Detail(name, argument));
                }
                if let "centroid_no_perspective" | "sample_no_perspective" = attribute_name.as_str() {
                    attributes.push(MslAttribute::Detail("sampling", attribute_name));
                }
                self.eat(&TokenKind::Comma);
            }
        }
        Ok(attributes)
    }

    /// An attribute index: a number, a named constant, a place in a constant list (Unity's
    /// `color(xlt_remap_o[0])`), or a sum of them.
    fn attribute_index(&self, name: &str, argument: Option<&str>) -> Result<u32, String> {
        let text = argument.unwrap_or_default();
        let mut total = 0i64;
        for term in text.split(',').next().unwrap_or_default().split('+') {
            let value = term.parse::<i64>().ok().or_else(|| self.constants.get(term).copied());
            total += value.ok_or_else(|| format!("[[{name}({text})]] does not name a known constant"))?;
        }
        u32::try_from(total).map_err(|_| format!("[[{name}({text})]] is out of range"))
    }

    fn decode_attribute(&self, name: &str, argument: Option<&str>) -> Result<MslAttribute, String> {
        let index = || self.attribute_index(name, argument);
        Ok(match name {
            "position" => MslAttribute::Position,
            "point_size" => MslAttribute::PointSize,
            "point_coord" => MslAttribute::PointCoord,
            "front_facing" => MslAttribute::FrontFacing,
            "vertex_id" => MslAttribute::VertexId,
            "instance_id" => MslAttribute::InstanceId,
            "base_vertex" => MslAttribute::BaseVertex,
            "base_instance" => MslAttribute::BaseInstance,
            "stage_in" => MslAttribute::StageIn,
            "flat" => MslAttribute::Flat,
            "center_no_perspective" | "centroid_no_perspective" | "sample_no_perspective" => MslAttribute::Straight,
            "attribute" => MslAttribute::Attribute(index()?),
            "buffer" => MslAttribute::Buffer(index()?),
            "threadgroup" => MslAttribute::Threadgroup(index()?),
            "texture" => MslAttribute::Texture(index()?),
            "sampler" => MslAttribute::Sampler(index()?),
            "color" => MslAttribute::Color(index()?),
            "index" => MslAttribute::Index(index()?),
            "id" => MslAttribute::Id(index()?),
            "render_target_array_index" => MslAttribute::RenderTargetArrayIndex,
            "viewport_array_index" => MslAttribute::ViewportArrayIndex,
            "grid_origin" => MslAttribute::GridOrigin,
            "depth" => MslAttribute::Depth,
            // On a parameter it names a constant that leaves the parameter out; that changes nothing here.
            "function_constant" => index().map_or_else(
                |_| MslAttribute::Other(name.to_string()),
                MslAttribute::FunctionConstant,
            ),
            "user" => MslAttribute::User(argument.unwrap_or_default().to_string()),
            "sample_id" => MslAttribute::SampleId,
            "sample_mask" => MslAttribute::SampleMask,
            "primitive_id" => MslAttribute::PrimitiveId,
            "clip_distance" => MslAttribute::ClipDistance,
            "grid_size" => MslAttribute::GridSize,
            "threads_per_grid" => MslAttribute::ThreadsPerGrid,
            "threadgroups_per_grid" => MslAttribute::ThreadgroupsPerGrid,
            "thread_position_in_grid" => MslAttribute::ThreadPositionInGrid,
            "threadgroup_position_in_grid" => MslAttribute::ThreadgroupPositionInGrid,
            "thread_position_in_threadgroup" => MslAttribute::ThreadPositionInThreadgroup,
            "threads_per_threadgroup" => MslAttribute::ThreadsPerThreadgroup,
            "dispatch_threads_per_threadgroup" => MslAttribute::DispatchThreadsPerThreadgroup,
            "thread_index_in_threadgroup" => MslAttribute::ThreadIndexInThreadgroup,
            "thread_index_in_simdgroup" => MslAttribute::ThreadIndexInSimdgroup,
            "threads_per_simdgroup" => MslAttribute::ThreadsPerSimdgroup,
            "simdgroup_index_in_threadgroup" => MslAttribute::SimdgroupIndexInThreadgroup,
            "simdgroups_per_threadgroup" => MslAttribute::SimdgroupsPerThreadgroup,
            "thread_execution_width" => MslAttribute::ThreadExecutionWidth,
            "thread_index_in_quadgroup" => MslAttribute::ThreadIndexInQuadgroup,
            "quadgroup_index_in_threadgroup" => MslAttribute::QuadgroupIndexInThreadgroup,
            "quadgroups_per_threadgroup" => MslAttribute::QuadgroupsPerThreadgroup,
            other => MslAttribute::Other(other.to_string()),
        })
    }
}
