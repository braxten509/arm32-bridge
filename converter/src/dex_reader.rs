//! Reads the parts of a dex file (Android's compiled Java code) that the fixes need.
//!
//! Used by `dex.rs`, `dex_queries.rs`, `dex_phone_ids.rs` and `dex_http_client.rs`. It uses only the standard
//! library and trusts the file's own offsets, so callers check a dex file's header first when it comes from
//! outside.
//!
//! Main parts, in order: `Dex` (strings, types, fields and methods by index), `instruction_length()`,
//! `methods()` (every method with code in a class) and `instructions()` (the instructions of one method).

pub struct Dex<'a> {
    pub data: &'a [u8],
}

impl<'a> Dex<'a> {
    pub fn half(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.data[at], self.data[at + 1]])
    }
    pub fn word(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.data[at..at + 4].try_into().unwrap())
    }
    pub fn uleb(&self, at: &mut usize) -> u32 {
        let mut value = 0u32;
        for shift in (0..35).step_by(7) {
            let byte = self.data[*at];
            *at += 1;
            value |= u32::from(byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                break;
            }
        }
        value
    }
    pub fn string(&self, index: u32) -> String {
        let mut at = self.word(self.word(0x3C) as usize + index as usize * 4) as usize;
        self.uleb(&mut at);
        let end = self.data[at..]
            .iter()
            .position(|&byte| byte == 0)
            .map_or(self.data.len(), |length| at + length);
        String::from_utf8_lossy(&self.data[at..end]).into_owned()
    }
    pub fn type_name(&self, index: u32) -> String {
        self.string(self.word(self.word(0x44) as usize + index as usize * 4))
    }
    pub fn type_index(&self, name: &str) -> Option<u32> {
        (0..self.word(0x40)).find(|&index| self.type_name(index) == name)
    }
    /// The type indices of the interfaces class definition `class` implements.
    pub fn interfaces(&self, class_def: usize) -> Vec<u32> {
        let list = self.word(class_def + 12) as usize;
        if list == 0 {
            return Vec::new();
        }
        (0..self.word(list) as usize)
            .map(|i| self.half(list + 4 + i * 2).into())
            .collect()
    }
    /// `Lclass;.name:type` like dexdump prints a field reference.
    pub fn field(&self, index: u32) -> String {
        let at = self.word(0x54) as usize + index as usize * 8;
        let (class, kind, name) = (self.half(at), self.half(at + 2), self.word(at + 4));
        format!(
            "{}.{}:{}",
            self.type_name(class.into()),
            self.string(name),
            self.type_name(kind.into())
        )
    }
    /// The index of the method reference printed as `Lclass;.name:(params)return`.
    pub fn method_index(&self, full_name: &str) -> Option<u32> {
        (0..self.word(0x58)).find(|&index| self.method(index).0 == full_name)
    }
    /// (`Lclass;.name:(params)return`, name, signature) of a method reference.
    pub fn method(&self, index: u32) -> (String, String, String) {
        let at = self.word(0x5C) as usize + index as usize * 8;
        let (class, proto, name) = (self.half(at), self.half(at + 2), self.word(at + 4));
        let proto_at = self.word(0x4C) as usize + proto as usize * 12;
        let (returns, parameters) = (self.word(proto_at + 4), self.word(proto_at + 8) as usize);
        let mut signature = String::from("(");
        if parameters != 0 {
            for i in 0..self.word(parameters) as usize {
                signature.push_str(&self.type_name(self.half(parameters + 4 + i * 2).into()));
            }
        }
        signature.push(')');
        signature.push_str(&self.type_name(returns));
        let name = self.string(name);
        (
            format!("{}.{}:{}", self.type_name(class.into()), name, signature),
            name,
            signature,
        )
    }
}

/// Opcodes longer than one 16-bit unit: (first opcode, last opcode, length in units).
///
/// Every opcode not listed is one unit long.
const LONG_OPCODES: &[(u16, u16, usize)] = &[
    (0x02, 0x02, 2),
    (0x05, 0x05, 2),
    (0x08, 0x08, 2),
    (0x13, 0x13, 2),
    (0x15, 0x16, 2),
    (0x19, 0x1A, 2),
    (0x1C, 0x1C, 2),
    (0x1F, 0x20, 2),
    (0x22, 0x23, 2),
    (0x29, 0x29, 2),
    (0x2D, 0x3D, 2),
    (0x44, 0x6D, 2),
    (0x90, 0xAF, 2),
    (0xD0, 0xE2, 2),
    (0xFE, 0xFF, 2),
    (0x03, 0x03, 3),
    (0x06, 0x06, 3),
    (0x09, 0x09, 3),
    (0x14, 0x14, 3),
    (0x17, 0x17, 3),
    (0x1B, 0x1B, 3),
    (0x24, 0x26, 3),
    (0x2A, 0x2C, 3),
    (0x6E, 0x72, 3),
    (0x74, 0x78, 3),
    (0xFC, 0xFD, 3),
    (0xFA, 0xFB, 4),
    (0x18, 0x18, 5),
];

/// Length in 16-bit units of the instruction at `units[0]` (payloads included).
pub fn instruction_length(units: &[u16]) -> usize {
    let opcode = units[0] & 0xFF;
    match units[0] {
        0x0100 => return 4 + units[1] as usize * 2,
        0x0200 => return 2 + units[1] as usize * 4,
        0x0300 => {
            let width = units[1] as usize;
            let count = units[2] as usize | (units[3] as usize) << 16;
            return 4 + (count * width).div_ceil(2);
        }
        _ => {}
    }
    LONG_OPCODES
        .iter()
        .find(|&&(first, last, _)| (first..=last).contains(&opcode))
        .map_or(1, |&(_, _, length)| length)
}

/// The (method index, code offset) of every method with code in class definition `class_def`.
pub fn methods(dex: &Dex, class_def: usize) -> Vec<(u32, usize)> {
    let class_data = dex.word(class_def + 24) as usize;
    if class_data == 0 {
        return Vec::new();
    }
    let mut at = class_data;
    let counts: Vec<u32> = (0..4).map(|_| dex.uleb(&mut at)).collect();
    for _ in 0..counts[0] + counts[1] {
        dex.uleb(&mut at);
        dex.uleb(&mut at);
    }
    let mut found = Vec::new();
    for list in [counts[2], counts[3]] {
        let mut method_index = 0;
        for _ in 0..list {
            method_index += dex.uleb(&mut at);
            dex.uleb(&mut at);
            let code = dex.uleb(&mut at) as usize;
            if code != 0 {
                found.push((method_index, code));
            }
        }
    }
    found
}

/// The instructions of the method whose code item starts at `code`: (offset in the file, units).
pub fn instructions(dex: &Dex, code: usize) -> Vec<(usize, Vec<u16>)> {
    let size = dex.word(code + 12) as usize;
    let start = code + 16;
    let units: Vec<u16> = (0..size).map(|i| dex.half(start + i * 2)).collect();
    let mut list = Vec::new();
    let mut pc = 0;
    while pc < size {
        let length = instruction_length(&units[pc..]).max(1).min(size - pc);
        list.push((start + pc * 2, units[pc..pc + length].to_vec()));
        pc += length;
    }
    list
}
