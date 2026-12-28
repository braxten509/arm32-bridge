//! Objective-C type encodings and armv7/AAPCS64 layout calculations.
//!
//! Used by `objects::{bridge, classes, convert, forward, functions, selectors}` to parse method
//! signatures (`"v12@0:4@8"`, `"{CGRect={CGPoint=ff}{CGSize=ff}}"`) and compute 32-bit armv7
//! argument word offsets, sizes, alignment, and hidden struct-return rules.
//!
//! Pure Rust with no runtime dependencies; its unit tests also verify `super::selectors` against
//! the parsed encoding rules.
//!
//! Main parts, in order: `CGFloat` struct constants, `Ty` and `Signature` layout types, public
//! helpers (`align_up`, `parse_one`), the private `Parser`, and unit tests.

/// Struct names whose `f` fields are `CGFloat` (`double` on the 64-bit host).
const CGFLOAT_STRUCTS: &[&str] = &[
    "CGPoint",
    "CGSize",
    "CGRect",
    "CGAffineTransform",
    "UIEdgeInsets",
    "UIOffset",
    "CGVector",
    "CATransform3D",
];

/// Standard armv7 register word and pointer width in bytes.
const WORD_BYTES: u32 = 4;
/// Size in bytes of 64-bit scalar types (`double`, `long long`) on armv7.
const DOUBLE_WORD_BYTES: u32 = 8;

/// A parsed Objective-C type encoding node.
#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Void,
    /// `c` (`BOOL` on armv7), `C`.
    Char {
        signed: bool,
    },
    /// `s`, `S` (`unichar`).
    Short {
        signed: bool,
    },
    /// `i`, `I`, `l`, `L` (`NSInteger`, `NSUInteger`, `long`: 4 bytes on armv7).
    Int {
        signed: bool,
    },
    /// `q`, `Q`.
    LongLong {
        signed: bool,
    },
    /// `B` (C99 `bool`).
    Bool,
    /// `f`: `CGFloat` or C `float` (the guest cannot tell; see [`Ty::is_cgfloat_struct`]).
    Float,
    /// `d`.
    Double,
    /// `@`, `@"Name"`.
    Object,
    /// `@?`.
    Block,
    /// `#`.
    Class,
    /// `:`.
    Selector,
    /// `*` (`char *`).
    CString,
    /// `^type`, `^?` (function pointer).
    Pointer(Box<Ty>),
    /// `{Name=fields}`; fields may be empty for opaque structs (`{CGColor=}`).
    Struct {
        name: String,
        fields: Vec<Ty>,
    },
    /// `(Name=fields)`.
    Union {
        name: String,
        fields: Vec<Ty>,
    },
    /// `[count type]`.
    Array {
        count: u32,
        element: Box<Ty>,
    },
    /// `?` (unknown, such as a function type).
    Unknown,
}

impl Ty {
    /// Size in bytes on armv7.
    pub fn guest_size(&self) -> u32 {
        match self {
            Ty::Void => 0,
            Ty::Char { .. } | Ty::Bool => 1,
            Ty::Short { .. } => 2,
            Ty::LongLong { .. } | Ty::Double => DOUBLE_WORD_BYTES,
            Ty::Struct { fields, .. } => {
                let mut size = 0;
                for field in fields {
                    size = align_up(size, field.guest_align()) + field.guest_size();
                }
                align_up(size, self.guest_align())
            }
            Ty::Union { fields, .. } => {
                align_up(fields.iter().map(Ty::guest_size).max().unwrap_or(0), self.guest_align())
            }
            Ty::Array { count, element } => count * element.guest_size(),
            _ => WORD_BYTES,
        }
    }

    /// Alignment in bytes on armv7 iOS (8-byte scalars are 4-byte aligned).
    pub fn guest_align(&self) -> u32 {
        match self {
            Ty::Void => 1,
            Ty::Char { .. } | Ty::Bool => 1,
            Ty::Short { .. } => 2,
            Ty::Struct { fields, .. } | Ty::Union { fields, .. } => {
                fields.iter().map(Ty::guest_align).max().unwrap_or(1)
            }
            Ty::Array { element, .. } => element.guest_align(),
            _ => WORD_BYTES,
        }
    }

    /// Whether this type is a composite aggregate (struct, union, or fixed array).
    pub fn is_struct(&self) -> bool {
        matches!(self, Ty::Struct { .. } | Ty::Union { .. } | Ty::Array { .. })
    }

    /// Whether this is a struct whose float fields represent `CGFloat`.
    pub fn is_cgfloat_struct(&self) -> bool {
        matches!(self, Ty::Struct { name, .. } if CGFLOAT_STRUCTS.contains(&name.as_str()))
    }

    /// Whether armv7 returns this type through a hidden first pointer (`objc_msgSend_stret`).
    pub fn guest_returns_in_memory(&self) -> bool {
        self.is_struct() && self.guest_size() > WORD_BYTES
    }

    /// Whether this is an object-like type that the boundary turns into proxies.
    pub fn is_object(&self) -> bool {
        matches!(self, Ty::Object | Ty::Block | Ty::Class)
    }
}

/// A parsed method type string: return type, then every argument including `self` and `_cmd`.
#[derive(Clone, Debug, PartialEq)]
pub struct Signature {
    pub ret: Ty,
    pub args: Vec<Ty>,
}

impl Signature {
    /// Parses any Objective-C type string: a method's, a C function's, or a block's.
    pub fn parse(text: &str) -> Result<Signature, String> {
        let mut parser = Parser {
            bytes: text.as_bytes(),
            index: 0,
        };
        let return_type = parser.parse_type()?;
        parser.skip_offset();
        let mut arguments = Vec::new();
        while parser.index < parser.bytes.len() {
            arguments.push(parser.parse_type()?);
            parser.skip_offset();
        }
        Ok(Signature {
            ret: return_type,
            args: arguments,
        })
    }

    /// Parses a method type string, requiring at least `self` and `_cmd`.
    pub fn parse_method(text: &str) -> Result<Signature, String> {
        let signature = Signature::parse(text)?;
        if signature.args.len() < 2 {
            return Err(format!("method type {text:?} lacks self and _cmd"));
        }
        Ok(signature)
    }

    /// Word offset (from `r0`) of each argument on armv7.
    ///
    /// Arguments are packed in 4-byte steps without even-register padding for 8-byte types on
    /// iOS; words 0-3 are `r0`-`r3` and the rest live on the stack. A hidden struct-return
    /// pointer shifts every argument up by one word.
    pub fn guest_arg_words(&self) -> Vec<u32> {
        let mut word = u32::from(self.ret.guest_returns_in_memory());
        self.args
            .iter()
            .map(|argument| {
                let offset = word;
                word += argument.guest_size().div_ceil(WORD_BYTES).max(1);
                offset
            })
            .collect()
    }

    /// Total 32-bit argument words across registers and stack.
    pub fn guest_total_words(&self) -> u32 {
        let words = self.guest_arg_words();
        match (words.last(), self.args.last()) {
            (Some(last_word), Some(last_argument)) => {
                last_word + last_argument.guest_size().div_ceil(WORD_BYTES).max(1)
            }
            _ => u32::from(self.ret.guest_returns_in_memory()),
        }
    }
}

/// Rounds `value` up to the next multiple of `align` (treating 0 as 1).
pub fn align_up(value: u32, align: u32) -> u32 {
    let step = align.max(1);
    value.div_ceil(step) * step
}

/// Parses the first type of `text` and returns it with the byte length consumed (including offsets).
pub fn parse_one(text: &str) -> Result<(Ty, usize), String> {
    let mut parser = Parser {
        bytes: text.as_bytes(),
        index: 0,
    };
    let parsed_type = parser.parse_type()?;
    parser.skip_offset();
    Ok((parsed_type, parser.index))
}

struct Parser<'a> {
    bytes: &'a [u8],
    index: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.index).copied()
    }

    fn skip_offset(&mut self) {
        while matches!(self.peek(), Some(b'0'..=b'9' | b'-')) {
            self.index += 1;
        }
    }

    fn number(&mut self) -> u32 {
        let mut value = 0u32;
        while let Some(digit @ b'0'..=b'9') = self.peek() {
            value = value.saturating_mul(10).saturating_add(u32::from(digit - b'0'));
            self.index += 1;
        }
        value
    }

    fn fail<T>(&self, message: &str) -> Result<T, String> {
        Err(format!(
            "{message} at {} in {:?}",
            self.index,
            String::from_utf8_lossy(self.bytes)
        ))
    }

    fn parse_type(&mut self) -> Result<Ty, String> {
        // Qualifiers: const, in, inout, out, bycopy, byref, oneway, atomic.
        while matches!(self.peek(), Some(b'r' | b'n' | b'N' | b'o' | b'O' | b'R' | b'V' | b'A')) {
            self.index += 1;
        }
        let Some(code) = self.peek() else {
            return self.fail("type expected");
        };
        self.index += 1;
        Ok(match code {
            b'v' => Ty::Void,
            b'c' => Ty::Char { signed: true },
            b'C' => Ty::Char { signed: false },
            b's' => Ty::Short { signed: true },
            b'S' => Ty::Short { signed: false },
            b'i' | b'l' => Ty::Int { signed: true },
            b'I' | b'L' => Ty::Int { signed: false },
            b'q' => Ty::LongLong { signed: true },
            b'Q' => Ty::LongLong { signed: false },
            b'B' => Ty::Bool,
            b'f' => Ty::Float,
            b'd' => Ty::Double,
            b'#' => Ty::Class,
            b':' => Ty::Selector,
            b'*' => Ty::CString,
            b'?' => Ty::Unknown,
            b'@' => match self.peek() {
                Some(b'?') => {
                    self.index += 1;
                    Ty::Block
                }
                Some(b'"') => {
                    let closing = self.bytes[self.index + 1..].iter().position(|&byte| byte == b'"');
                    match closing {
                        Some(offset) => self.index += offset + 2,
                        None => return self.fail("unclosed class name"),
                    }
                    Ty::Object
                }
                _ => Ty::Object,
            },
            b'^' => Ty::Pointer(Box::new(self.parse_type()?)),
            b'[' => {
                let count = self.number();
                let element = self.parse_type()?;
                if self.peek() != Some(b']') {
                    return self.fail("']' expected");
                }
                self.index += 1;
                Ty::Array {
                    count,
                    element: Box::new(element),
                }
            }
            b'{' | b'(' => {
                let close = if code == b'{' { b'}' } else { b')' };
                let start = self.index;
                while !matches!(self.peek(), Some(b'=') | None) && self.peek() != Some(close) {
                    self.index += 1;
                }
                let name = String::from_utf8_lossy(&self.bytes[start..self.index]).into_owned();
                let mut fields = Vec::new();
                if self.peek() == Some(b'=') {
                    self.index += 1;
                    while self.peek() != Some(close) {
                        if self.peek().is_none() {
                            return self.fail("unclosed struct");
                        }
                        // Field names ("x"field) appear in ivar encodings.
                        if self.peek() == Some(b'"') {
                            let closing = self.bytes[self.index + 1..].iter().position(|&byte| byte == b'"');
                            match closing {
                                Some(offset) => self.index += offset + 2,
                                None => return self.fail("unclosed field name"),
                            }
                        }
                        fields.push(self.parse_type()?);
                    }
                }
                if self.peek() != Some(close) {
                    return self.fail("struct end expected");
                }
                self.index += 1;
                if code == b'{' {
                    Ty::Struct { name, fields }
                } else {
                    Ty::Union { name, fields }
                }
            }
            b'b' => {
                // Bit fields only appear inside structs; treat as an int's worth.
                self.number();
                Ty::Int { signed: false }
            }
            other => return self.fail(&format!("unknown type {:?}", other as char)),
        })
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    fn rect_type() -> Ty {
        Signature::parse("{CGRect={CGPoint=ff}{CGSize=ff}}@:").unwrap().ret
    }

    #[own_test]
    fn method_types_parse_with_offsets_qualifiers_and_class_names() {
        let signature = Signature::parse("c16@0:4@\"UIApplication\"8r^{__CFDictionary=}12").unwrap();
        assert_eq!(signature.ret, Ty::Char { signed: true });
        assert_eq!(signature.args[0], Ty::Object);
        assert_eq!(signature.args[1], Ty::Selector);
        assert_eq!(signature.args[2], Ty::Object);
        assert!(matches!(
            &signature.args[3],
            Ty::Pointer(inner) if matches!(&**inner, Ty::Struct { name, fields } if name == "__CFDictionary" && fields.is_empty())
        ));
        assert_eq!(Signature::parse("v@:@?").unwrap().args[2], Ty::Block);
        let enumeration = Signature::parse("I@:^{NSFastEnumerationState=I^@^I[5I]}^@I").unwrap();
        let Ty::Pointer(state) = &enumeration.args[2] else {
            panic!()
        };
        assert_eq!(state.guest_size(), 32);
        // C functions (NSLog's "v@") and blocks ("v4@?0") have no self/_cmd;
        // only method types must have them.
        assert_eq!(Signature::parse("v@").unwrap().args, [Ty::Object]);
        assert_eq!(Signature::parse("v4@?0").unwrap().args, [Ty::Block]);
        assert!(Signature::parse_method("v@").is_err());
        assert!(Signature::parse_method("v@:").is_ok());
        assert!(Signature::parse("v@:{CGPoint=ff").is_err());
    }

    #[own_test]
    fn armv7_sizes_alignment_and_struct_returns() {
        assert_eq!((rect_type().guest_size(), rect_type().guest_align()), (16, 4));
        assert!(rect_type().guest_returns_in_memory() && rect_type().is_cgfloat_struct());
        let range = Signature::parse("{_NSRange=II}@:").unwrap().ret;
        assert!(range.guest_returns_in_memory() && !range.is_cgfloat_struct());
        // A struct of one 4-byte field comes back in r0.
        assert!(!Signature::parse("{Small=i}@:").unwrap().ret.guest_returns_in_memory());
        // double/long long: 8 bytes but 4-byte aligned on iOS armv7.
        let mixed = Signature::parse("{M=cdi}@:").unwrap().ret;
        assert_eq!((mixed.guest_size(), mixed.guest_align()), (16, 4));
    }

    #[own_test]
    fn argument_words_pack_without_even_register_padding() {
        // self, _cmd, int, double, float -> words 0,1,2,3-4,5
        let signature = Signature::parse("v@:idf").unwrap();
        assert_eq!(signature.guest_arg_words(), [0, 1, 2, 3, 5]);
        assert_eq!(signature.guest_total_words(), 6);
        // A CGRect return goes through r0: self is r1.
        let signature =
            Signature::parse("{CGRect={CGPoint=ff}{CGSize=ff}}@:{CGRect={CGPoint=ff}{CGSize=ff}}@").unwrap();
        assert_eq!(signature.guest_arg_words(), [1, 2, 3, 7]);
        // A BOOL argument still takes a whole word.
        assert_eq!(Signature::parse("v@:c@").unwrap().guest_arg_words(), [0, 1, 2, 3]);
    }

    #[own_test]
    fn framework_table_parses_and_has_each_selector_once() {
        let table = super::super::selectors::FrameworkSelectors::builtin();
        assert!(table.len() > 500);
        let frame_row = table.get("frame").unwrap();
        assert!(frame_row.signature.ret.guest_returns_in_memory());
        assert_eq!(
            table.get("stringWithFormat:").unwrap().varargs,
            super::super::selectors::Varargs::Format
        );
        assert_eq!(
            table.get("arrayWithObjects:").unwrap().varargs,
            super::super::selectors::Varargs::NilList
        );
        assert!(table.get("numberWithFloat:").unwrap().real_float && !table.get("setAlpha:").unwrap().real_float);
        assert!(table.get("noSuchSelector:").is_none());
    }

    #[own_test]
    fn host_methods_taking_single_float_have_float_rows() {
        // Our framework methods that take a C float (f32), not a CGFloat. A
        // game may implement the same selector name on its own class (the
        // game's types then say only 'f', read as CGFloat), so each needs a
        // row marked float or the host reads half of a double (1.0 becomes 0).
        let table = super::super::selectors::FrameworkSelectors::builtin();
        let selectors = [
            "setVolume:",
            "setPan:",
            "setRate:",
            "setFloat:forKey:",
            "setShadowOpacity:",
            "setRemoteParticipantVolume:",
            "setVolume:atTime:",
            "setVolumeRampFromStartVolume:toEndVolume:timeRange:",
        ];
        for selector in selectors {
            let row = table.get(selector).unwrap_or_else(|| panic!("{selector} has no row"));
            assert!(row.real_float, "{selector} is not marked float");
        }
    }
}
