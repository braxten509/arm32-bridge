//! ARM64 core instruction encoder: register constants, branches, arithmetic, logic, and flags.
//!
//! Used by `src/translator/{thumb,arm,vfp,neon,engine}.rs` to build native ARM64 machine code
//! buffers. Uses `emit_vector` for floating-point and SIMD opcodes, and shares `Asm` with
//! `emit_bits_memory` and `emit_vector`.
//!
//! Main parts, in order: register aliases and opcode tables (`cond`, `shift`), `Label` and `Asm`
//! buffer management, branches, atomics/barriers, constants, moves, add/sub, logical operations,
//! conditional select/compare, and system-flag instructions.

pub use super::emit_vector::{fp, simd};

pub type Reg = u32;
pub const ZR: Reg = 31;
pub const SP: Reg = 31;

/// A64 condition codes; ARM32 uses the same numbers.
pub mod cond {
    pub const EQ: u32 = 0;
    pub const NE: u32 = 1;
    pub const CS: u32 = 2;
    pub const CC: u32 = 3;
    pub const MI: u32 = 4;
    pub const PL: u32 = 5;
    pub const VS: u32 = 6;
    pub const VC: u32 = 7;
    pub const HI: u32 = 8;
    pub const LS: u32 = 9;
    pub const GE: u32 = 10;
    pub const LT: u32 = 11;
    pub const GT: u32 = 12;
    pub const LE: u32 = 13;
    pub const AL: u32 = 14;

    pub fn invert(condition: u32) -> u32 {
        condition ^ 1
    }
}

/// Shift kinds for shifted-register operands (same numbers as ARM32).
pub mod shift {
    pub const LSL: u32 = 0;
    pub const LSR: u32 = 1;
    pub const ASR: u32 = 2;
    pub const ROR: u32 = 3;
}

#[derive(Clone, Copy, Debug)]
pub struct Label(usize);

enum Fixup {
    /// b / bl: imm26 at bits 0-25.
    Branch26,
    /// b.cond / cbz / cbnz: imm19 at bits 5-23.
    Branch19,
    /// tbz / tbnz: imm14 at bits 5-18.
    Branch14,
}

#[derive(Default)]
pub struct Asm {
    pub code: Vec<u32>,
    labels: Vec<Option<usize>>,
    fixups: Vec<(usize, Label, Fixup)>,
    /// Exits to a fixed guest pc: (word index of a `nop` to patch into `b <block>`, guest pc).
    pub links: Vec<(usize, u32)>,
    /// Exits may not link to other blocks or use the jump table (host FPCR is not in the guest's mode).
    pub no_link: bool,
    /// Host FPCR is in NEON mode: linked exits put the guest's VFP mode back first
    /// (the next block expects it).
    pub vfp_restore: bool,
    /// Guest address of the block's first instruction (`emit_exit` skips the
    /// preempt check on exits to higher addresses).
    pub block_start: u32,
}

impl Asm {
    pub fn new() -> Asm {
        // Room for a typical block, so translating one rarely regrows these.
        Asm {
            code: Vec::with_capacity(512),
            labels: Vec::with_capacity(32),
            fixups: Vec::with_capacity(32),
            links: Vec::with_capacity(8),
            ..Asm::default()
        }
    }

    pub fn len(&self) -> usize {
        self.code.len()
    }

    pub fn is_empty(&self) -> bool {
        self.code.is_empty()
    }

    pub fn emit(&mut self, word: u32) {
        self.code.push(word);
    }

    /// Remembers the current position so a failed translation can be undone.
    pub fn checkpoint(&self) -> (usize, usize, usize) {
        (self.code.len(), self.labels.len(), self.fixups.len())
    }

    pub fn rollback(&mut self, checkpoint: (usize, usize, usize)) {
        self.code.truncate(checkpoint.0);
        self.labels.truncate(checkpoint.1);
        self.fixups.truncate(checkpoint.2);
        self.links.retain(|&(at, _)| at < checkpoint.0);
    }

    pub fn label(&mut self) -> Label {
        self.labels.push(None);
        Label(self.labels.len() - 1)
    }

    pub fn bind(&mut self, label: Label) {
        self.labels[label.0] = Some(self.code.len());
    }

    /// Resolves branches to labels. Panics if a label was never bound.
    pub fn finish(&mut self) {
        for (at, label, kind) in self.fixups.drain(..) {
            let target = self.labels[label.0].expect("branch to an unbound label");
            let delta = target as i64 - at as i64;
            let word = &mut self.code[at];
            match kind {
                Fixup::Branch26 => *word |= (delta as u32) & 0x03FF_FFFF,
                Fixup::Branch19 => *word |= ((delta as u32) & 0x7FFFF) << 5,
                Fixup::Branch14 => *word |= ((delta as u32) & 0x3FFF) << 5,
            }
        }
    }

    // ---- branches ----

    pub fn branch_to(&mut self, label: Label) {
        self.fixups.push((self.code.len(), label, Fixup::Branch26));
        self.emit(0x1400_0000);
    }

    pub fn branch_cond_to(&mut self, condition: u32, label: Label) {
        self.fixups.push((self.code.len(), label, Fixup::Branch19));
        self.emit(0x5400_0000 | condition);
    }

    pub fn cbz_w_to(&mut self, rt: Reg, label: Label) {
        self.fixups.push((self.code.len(), label, Fixup::Branch19));
        self.emit(0x3400_0000 | rt);
    }

    pub fn cbnz_w_to(&mut self, rt: Reg, label: Label) {
        self.fixups.push((self.code.len(), label, Fixup::Branch19));
        self.emit(0x3500_0000 | rt);
    }

    pub fn cbz_x_to(&mut self, rt: Reg, label: Label) {
        self.fixups.push((self.code.len(), label, Fixup::Branch19));
        self.emit(0xB400_0000 | rt);
    }

    pub fn cbnz_x_to(&mut self, rt: Reg, label: Label) {
        self.fixups.push((self.code.len(), label, Fixup::Branch19));
        self.emit(0xB500_0000 | rt);
    }

    /// tbz / tbnz on bit `bit` (0-31) of a w register.
    pub fn tbz_to(&mut self, rt: Reg, bit: u32, label: Label) {
        self.fixups.push((self.code.len(), label, Fixup::Branch14));
        self.emit(0x3600_0000 | (bit << 19) | rt);
    }

    pub fn tbnz_to(&mut self, rt: Reg, bit: u32, label: Label) {
        self.fixups.push((self.code.len(), label, Fixup::Branch14));
        self.emit(0x3700_0000 | (bit << 19) | rt);
    }

    /// b with a word offset (for jumps to code outside this buffer, patched later).
    pub fn branch_offset(&mut self, words: i64) {
        self.emit(0x1400_0000 | (words as u32 & 0x03FF_FFFF));
    }

    pub fn br(&mut self, rn: Reg) {
        self.emit(0xD61F_0000 | (rn << 5));
    }

    pub fn blr(&mut self, rn: Reg) {
        self.emit(0xD63F_0000 | (rn << 5));
    }

    pub fn ret(&mut self) {
        self.emit(0xD65F_03C0);
    }

    pub fn nop(&mut self) {
        self.emit(0xD503_201F);
    }

    // ---- atomics and barriers ----

    pub fn dmb_ish(&mut self) {
        self.emit(0xD503_3BBF);
    }

    pub fn dsb_ish(&mut self) {
        self.emit(0xD503_3B9F);
    }

    pub fn isb(&mut self) {
        self.emit(0xD503_3FDF);
    }

    pub fn clrex(&mut self) {
        self.emit(0xD503_3F5F);
    }

    /// SWPAL: rt gets the old [rn], [rn] gets rs (size as for `casal`).
    pub fn swpal(&mut self, size: u32, rs: Reg, rt: Reg, rn: Reg) {
        self.emit(0x38E0_8000 | (size << 30) | (rs << 16) | (rn << 5) | rt);
    }

    /// CASAL: compare [rn] with rs, store rt if equal; rs gets the old value.
    /// `size`: 0 byte, 1 halfword, 2 word, 3 doubleword (x registers).
    pub fn casal(&mut self, size: u32, rs: Reg, rt: Reg, rn: Reg) {
        self.emit(0x08E0_FC00 | (size << 30) | (rs << 16) | (rn << 5) | rt);
    }

    /// LDAXR{B,H} / LDAXR (size as for `casal`).
    pub fn ldaxr(&mut self, size: u32, rt: Reg, rn: Reg) {
        self.emit(0x085F_FC00 | (size << 30) | (rn << 5) | rt);
    }

    /// STLXR{B,H} / STLXR: ws = 0 on success (size as for `casal`).
    pub fn stlxr(&mut self, size: u32, ws: Reg, rt: Reg, rn: Reg) {
        self.emit(0x0800_FC00 | (size << 30) | (ws << 16) | (rn << 5) | rt);
    }

    /// x(rd) = x(rn) + (x(rm) >> amount), arithmetic shift.
    pub fn add_x_asr(&mut self, rd: Reg, rn: Reg, rm: Reg, amount: u32) {
        self.emit(0x8B80_0000 | (rm << 16) | (amount << 10) | (rn << 5) | rd);
    }

    // ---- constants ----

    /// Loads any 32-bit value into a w register (1-2 instructions).
    pub fn mov_w_imm(&mut self, rd: Reg, value: u32) {
        let (low, high) = (value & 0xFFFF, value >> 16);
        if high == 0 {
            self.emit(0x5280_0000 | (low << 5) | rd); // movz
        } else if low == 0 {
            self.emit(0x52A0_0000 | (high << 5) | rd); // movz lsl 16
        } else if high == 0xFFFF {
            self.emit(0x1280_0000 | ((!value & 0xFFFF) << 5) | rd); // movn
        } else if low == 0xFFFF {
            self.emit(0x12A0_0000 | ((!value >> 16) << 5) | rd); // movn lsl 16
        } else {
            self.emit(0x5280_0000 | (low << 5) | rd);
            self.emit(0x72A0_0000 | (high << 5) | rd); // movk lsl 16
        }
    }

    /// Loads any 64-bit value into an x register.
    pub fn mov_x_imm(&mut self, rd: Reg, value: u64) {
        self.emit(0xD280_0000 | (((value & 0xFFFF) as u32) << 5) | rd);
        for hw in 1..4u32 {
            let part = ((value >> (hw * 16)) & 0xFFFF) as u32;
            if part != 0 {
                self.emit(0xF280_0000 | (hw << 21) | (part << 5) | rd);
            }
        }
    }

    // ---- register moves ----

    pub fn mov_w(&mut self, rd: Reg, rm: Reg) {
        if rd != rm {
            self.emit(0x2A00_03E0 | (rm << 16) | rd); // orr rd, wzr, rm
        }
    }

    pub fn mov_x(&mut self, rd: Reg, rm: Reg) {
        if rd != rm {
            self.emit(0xAA00_03E0 | (rm << 16) | rd);
        }
    }

    /// mov xd, sp / mov sp, xn (add with immediate 0 uses sp).
    pub fn mov_x_from_sp(&mut self, rd: Reg) {
        self.emit(0x9100_0000 | (SP << 5) | rd);
    }

    pub fn mov_sp_from_x(&mut self, rn: Reg) {
        self.emit(0x9100_0000 | (rn << 5) | SP);
    }

    // ---- add / sub ----

    fn add_sub_imm(&mut self, base: u32, rd: Reg, rn: Reg, imm: u32) {
        debug_assert!(imm < 4096);
        self.emit(base | (imm << 10) | (rn << 5) | rd);
    }

    pub fn add_w_imm(&mut self, rd: Reg, rn: Reg, imm: u32) {
        self.add_sub_imm(0x1100_0000, rd, rn, imm);
    }

    pub fn adds_w_imm(&mut self, rd: Reg, rn: Reg, imm: u32) {
        self.add_sub_imm(0x3100_0000, rd, rn, imm);
    }

    pub fn sub_w_imm(&mut self, rd: Reg, rn: Reg, imm: u32) {
        self.add_sub_imm(0x5100_0000, rd, rn, imm);
    }

    pub fn subs_w_imm(&mut self, rd: Reg, rn: Reg, imm: u32) {
        self.add_sub_imm(0x7100_0000, rd, rn, imm);
    }

    pub fn add_x_imm(&mut self, rd: Reg, rn: Reg, imm: u32) {
        self.add_sub_imm(0x9100_0000, rd, rn, imm);
    }

    pub fn sub_x_imm(&mut self, rd: Reg, rn: Reg, imm: u32) {
        self.add_sub_imm(0xD100_0000, rd, rn, imm);
    }

    fn add_sub_reg(&mut self, base: u32, rd: Reg, rn: Reg, rm: Reg, kind: u32, amount: u32) {
        debug_assert!(kind != shift::ROR && amount < 32);
        self.emit(base | (kind << 22) | (rm << 16) | (amount << 10) | (rn << 5) | rd);
    }

    pub fn add_w(&mut self, rd: Reg, rn: Reg, rm: Reg, kind: u32, amount: u32) {
        self.add_sub_reg(0x0B00_0000, rd, rn, rm, kind, amount);
    }

    pub fn adds_w(&mut self, rd: Reg, rn: Reg, rm: Reg, kind: u32, amount: u32) {
        self.add_sub_reg(0x2B00_0000, rd, rn, rm, kind, amount);
    }

    pub fn sub_w(&mut self, rd: Reg, rn: Reg, rm: Reg, kind: u32, amount: u32) {
        self.add_sub_reg(0x4B00_0000, rd, rn, rm, kind, amount);
    }

    pub fn subs_w(&mut self, rd: Reg, rn: Reg, rm: Reg, kind: u32, amount: u32) {
        self.add_sub_reg(0x6B00_0000, rd, rn, rm, kind, amount);
    }

    /// xd = xn + zero-extended wm (host address of a guest address).
    pub fn add_x_uxtw(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x8B20_0000 | (rm << 16) | (0b010 << 13) | (rn << 5) | rd);
    }

    /// add xd, xn, xm, lsl #amount
    pub fn add_x_lsl(&mut self, rd: Reg, rn: Reg, rm: Reg, amount: u32) {
        self.emit(0x8B00_0000 | (rm << 16) | (amount << 10) | (rn << 5) | rd);
    }

    pub fn add_x(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x8B00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn sub_x(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0xCB00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn adc_w(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x1A00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn adcs_w(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x3A00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn sbc_w(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x5A00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn sbcs_w(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x7A00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    // ---- logical (immediate) ----

    /// Encodes a 32-bit bitmask immediate as (immr, imms), if it has the
    /// repeating rotated-ones pattern A64 logical instructions accept.
    pub fn logical_immediate(value: u32) -> Option<(u32, u32)> {
        if value == 0 || value == u32::MAX {
            return None;
        }
        let mut size = 32u32;
        while size > 2 {
            let half = size / 2;
            let mask = (1u32 << half) - 1;
            if value & mask != (value >> half) & mask {
                break;
            }
            size = half;
        }
        let mask = if size == 32 { u32::MAX } else { (1u32 << size) - 1 };
        let element = value & mask;
        let ones = element.count_ones();
        let pattern = if ones == 32 { u32::MAX } else { (1u32 << ones) - 1 };
        let rotate_right = |bits: u32, rotation: u32| {
            if rotation == 0 {
                bits
            } else {
                ((bits >> rotation) | (bits << (size - rotation))) & mask
            }
        };
        let immr = (0..size).find(|&rotation| rotate_right(pattern, rotation) == element)?;
        let imms = ((!(size - 1) << 1) & 0x3F) | (ones - 1);
        Some((immr, imms))
    }

    fn logical_imm(&mut self, base: u32, rd: Reg, rn: Reg, value: u32) -> bool {
        match Asm::logical_immediate(value) {
            Some((immr, imms)) => {
                self.emit(base | (immr << 16) | (imms << 10) | (rn << 5) | rd);
                true
            }
            None => false,
        }
    }

    /// and wd, wn, #value; uses `scratch` when the value is not encodable.
    pub fn and_w_imm(&mut self, rd: Reg, rn: Reg, value: u32, scratch: Reg) {
        if value == u32::MAX {
            self.mov_w(rd, rn);
        } else if value == 0 {
            self.mov_w_imm(rd, 0);
        } else if !self.logical_imm(0x1200_0000, rd, rn, value) {
            self.mov_w_imm(scratch, value);
            self.and_w(rd, rn, scratch, shift::LSL, 0);
        }
    }

    pub fn orr_w_imm(&mut self, rd: Reg, rn: Reg, value: u32, scratch: Reg) {
        if value == 0 {
            self.mov_w(rd, rn);
        } else if value == u32::MAX {
            self.mov_w_imm(rd, u32::MAX);
        } else if !self.logical_imm(0x3200_0000, rd, rn, value) {
            self.mov_w_imm(scratch, value);
            self.orr_w(rd, rn, scratch, shift::LSL, 0);
        }
    }

    pub fn eor_w_imm(&mut self, rd: Reg, rn: Reg, value: u32, scratch: Reg) {
        if value == 0 {
            self.mov_w(rd, rn);
        } else if value == u32::MAX {
            self.mvn_w(rd, rn);
        } else if !self.logical_imm(0x5200_0000, rd, rn, value) {
            self.mov_w_imm(scratch, value);
            self.eor_w(rd, rn, scratch, shift::LSL, 0);
        }
    }

    /// add wd, wn, #value for any 32-bit value (wraps); uses `scratch` if needed.
    pub fn add_w_any(&mut self, rd: Reg, rn: Reg, value: u32, scratch: Reg) {
        let negative = value.wrapping_neg();
        if value == 0 {
            self.mov_w(rd, rn);
        } else if value < 4096 {
            self.add_w_imm(rd, rn, value);
        } else if negative < 4096 {
            self.sub_w_imm(rd, rn, negative);
        } else if value & 0xFFF == 0 && value < (1 << 24) {
            self.emit(0x1140_0000 | ((value >> 12) << 10) | (rn << 5) | rd); // add lsl 12
        } else if negative & 0xFFF == 0 && negative < (1 << 24) {
            self.emit(0x5140_0000 | ((negative >> 12) << 10) | (rn << 5) | rd);
        } else {
            self.mov_w_imm(scratch, value);
            self.add_w(rd, rn, scratch, shift::LSL, 0);
        }
    }

    // ---- logical (shifted register) ----

    fn logical(&mut self, base: u32, rd: Reg, rn: Reg, rm: Reg, kind: u32, amount: u32) {
        debug_assert!(amount < 32);
        self.emit(base | (kind << 22) | (rm << 16) | (amount << 10) | (rn << 5) | rd);
    }

    pub fn and_w(&mut self, rd: Reg, rn: Reg, rm: Reg, kind: u32, amount: u32) {
        self.logical(0x0A00_0000, rd, rn, rm, kind, amount);
    }

    pub fn bic_w(&mut self, rd: Reg, rn: Reg, rm: Reg, kind: u32, amount: u32) {
        self.logical(0x0A20_0000, rd, rn, rm, kind, amount);
    }

    pub fn orr_w(&mut self, rd: Reg, rn: Reg, rm: Reg, kind: u32, amount: u32) {
        self.logical(0x2A00_0000, rd, rn, rm, kind, amount);
    }

    pub fn orn_w(&mut self, rd: Reg, rn: Reg, rm: Reg, kind: u32, amount: u32) {
        self.logical(0x2A20_0000, rd, rn, rm, kind, amount);
    }

    pub fn eor_w(&mut self, rd: Reg, rn: Reg, rm: Reg, kind: u32, amount: u32) {
        self.logical(0x4A00_0000, rd, rn, rm, kind, amount);
    }

    pub fn ands_w(&mut self, rd: Reg, rn: Reg, rm: Reg, kind: u32, amount: u32) {
        self.logical(0x6A00_0000, rd, rn, rm, kind, amount);
    }

    pub fn and_x(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x8A00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn eor_x(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0xCA00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn orr_x(&mut self, rd: Reg, rn: Reg, rm: Reg, kind: u32, amount: u32) {
        self.emit(0xAA00_0000 | (kind << 22) | (rm << 16) | (amount << 10) | (rn << 5) | rd);
    }

    /// mvn wd, wm
    pub fn mvn_w(&mut self, rd: Reg, rm: Reg) {
        self.orn_w(rd, ZR, rm, shift::LSL, 0);
    }

    // ---- conditional select / compare ----

    pub fn csel_w(&mut self, rd: Reg, rn: Reg, rm: Reg, condition: u32) {
        self.emit(0x1A80_0000 | (rm << 16) | (condition << 12) | (rn << 5) | rd);
    }

    pub fn csinc_w(&mut self, rd: Reg, rn: Reg, rm: Reg, condition: u32) {
        self.emit(0x1A80_0400 | (rm << 16) | (condition << 12) | (rn << 5) | rd);
    }

    pub fn csinv_w(&mut self, rd: Reg, rn: Reg, rm: Reg, condition: u32) {
        self.emit(0x5A80_0000 | (rm << 16) | (condition << 12) | (rn << 5) | rd);
    }

    /// rd = condition ? 1 : 0
    pub fn cset_w(&mut self, rd: Reg, condition: u32) {
        self.csinc_w(rd, ZR, ZR, cond::invert(condition));
    }

    pub fn cmp_w(&mut self, rn: Reg, rm: Reg) {
        self.subs_w(ZR, rn, rm, shift::LSL, 0);
    }

    pub fn cmp_w_imm(&mut self, rn: Reg, imm: u32) {
        self.subs_w_imm(ZR, rn, imm);
    }

    pub fn tst_w(&mut self, rn: Reg, rm: Reg) {
        self.ands_w(ZR, rn, rm, shift::LSL, 0);
    }

    // ---- flags ----

    pub fn mrs_nzcv(&mut self, rt: Reg) {
        self.emit(0xD53B_4200 | rt);
    }

    pub fn msr_nzcv(&mut self, rt: Reg) {
        self.emit(0xD51B_4200 | rt);
    }

    /// rmif xn, #shift, #mask (FlagM): flag bits N Z C V (mask bits 3-0) from
    /// bits 3-0 of xn rotated right by `shift`.
    pub fn rmif(&mut self, rn: Reg, shift: u32, mask: u32) {
        debug_assert!(shift < 64 && mask < 16);
        self.emit(0xBA00_0400 | (shift << 15) | (rn << 5) | mask);
    }

    /// mrs xt, fpcr / msr fpcr, xt / mrs xt, fpsr / msr fpsr, xt
    pub fn mrs_fpcr(&mut self, rt: Reg) {
        self.emit(0xD53B_4400 | rt);
    }

    pub fn msr_fpcr(&mut self, rt: Reg) {
        self.emit(0xD51B_4400 | rt);
    }

    pub fn mrs_fpsr(&mut self, rt: Reg) {
        self.emit(0xD53B_4420 | rt);
    }

    pub fn msr_fpsr(&mut self, rt: Reg) {
        self.emit(0xD51B_4420 | rt);
    }
}
