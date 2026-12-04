//! ARM64 shift, bitfield, multiply/divide, and memory load/store encoders on `Asm`.
//!
//! Used by `src/translator/{thumb,arm,vfp,engine}.rs` through methods added to `emit::Asm`.
//! Uses `emit::{shift, Asm, Reg, SP, ZR}` from the sibling core encoder.
//!
//! Main parts, in order: shifts and bitfields, multiply/divide/bit tricks, guest indexed
//! memory accesses, and host offset/stack-pair load and store helpers.

use super::emit::{shift, Asm, Reg, SP, ZR};

impl Asm {
    // ---- shifts and bitfields ----

    pub fn lslv_w(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x1AC0_2000 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn lsrv_w(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x1AC0_2400 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn asrv_w(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x1AC0_2800 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn rorv_w(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x1AC0_2C00 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn lslv_x(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x9AC0_2000 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn lsrv_x(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x9AC0_2400 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn ubfm_w(&mut self, rd: Reg, rn: Reg, immr: u32, imms: u32) {
        self.emit(0x5300_0000 | (immr << 16) | (imms << 10) | (rn << 5) | rd);
    }

    pub fn sbfm_w(&mut self, rd: Reg, rn: Reg, immr: u32, imms: u32) {
        self.emit(0x1300_0000 | (immr << 16) | (imms << 10) | (rn << 5) | rd);
    }

    pub fn bfm_w(&mut self, rd: Reg, rn: Reg, immr: u32, imms: u32) {
        self.emit(0x3300_0000 | (immr << 16) | (imms << 10) | (rn << 5) | rd);
    }

    pub fn ubfm_x(&mut self, rd: Reg, rn: Reg, immr: u32, imms: u32) {
        self.emit(0xD340_0000 | (immr << 16) | (imms << 10) | (rn << 5) | rd);
    }

    pub fn sbfm_x(&mut self, rd: Reg, rn: Reg, immr: u32, imms: u32) {
        self.emit(0x9340_0000 | (immr << 16) | (imms << 10) | (rn << 5) | rd);
    }

    pub fn lsl_w_imm(&mut self, rd: Reg, rn: Reg, amount: u32) {
        let amount = amount & 31;
        self.ubfm_w(rd, rn, (32 - amount) & 31, 31 - amount);
    }

    pub fn lsr_w_imm(&mut self, rd: Reg, rn: Reg, amount: u32) {
        self.ubfm_w(rd, rn, amount & 31, 31);
    }

    pub fn asr_w_imm(&mut self, rd: Reg, rn: Reg, amount: u32) {
        self.sbfm_w(rd, rn, amount & 31, 31);
    }

    pub fn ror_w_imm(&mut self, rd: Reg, rn: Reg, amount: u32) {
        self.emit(0x1380_0000 | (rn << 16) | ((amount & 31) << 10) | (rn << 5) | rd);
        // extr
    }

    pub fn lsr_x_imm(&mut self, rd: Reg, rn: Reg, amount: u32) {
        self.ubfm_x(rd, rn, amount & 63, 63);
    }

    pub fn lsl_x_imm(&mut self, rd: Reg, rn: Reg, amount: u32) {
        let amount = amount & 63;
        self.ubfm_x(rd, rn, (64 - amount) & 63, 63 - amount);
    }

    pub fn ubfx_w(&mut self, rd: Reg, rn: Reg, lsb: u32, width: u32) {
        self.ubfm_w(rd, rn, lsb, lsb + width - 1);
    }

    pub fn sbfx_w(&mut self, rd: Reg, rn: Reg, lsb: u32, width: u32) {
        self.sbfm_w(rd, rn, lsb, lsb + width - 1);
    }

    /// Inserts the low `width` bits of rn into rd at `lsb`.
    pub fn bfi_w(&mut self, rd: Reg, rn: Reg, lsb: u32, width: u32) {
        self.bfm_w(rd, rn, (32 - lsb) & 31, width - 1);
    }

    pub fn uxtb_w(&mut self, rd: Reg, rn: Reg) {
        self.ubfm_w(rd, rn, 0, 7);
    }

    pub fn uxth_w(&mut self, rd: Reg, rn: Reg) {
        self.ubfm_w(rd, rn, 0, 15);
    }

    pub fn sxtb_w(&mut self, rd: Reg, rn: Reg) {
        self.sbfm_w(rd, rn, 0, 7);
    }

    pub fn sxth_w(&mut self, rd: Reg, rn: Reg) {
        self.sbfm_w(rd, rn, 0, 15);
    }

    /// ARM's UXTB16/SXTB16 (`add` None) and UXTAB16/SXTAB16: bytes 0 and 2
    /// of `source` zero- or sign-extended to halfwords, each added to `add`'s
    /// halfword with no carry between the halves. `scratch_low`/`scratch_high`
    /// are scratch (neither may be `source` or `add`).
    pub fn extend_bytes16(
        &mut self,
        rd: Reg,
        add: Option<Reg>,
        source: Reg,
        signed: bool,
        scratch_low: Reg,
        scratch_high: Reg,
    ) {
        for (out, lsb) in [(scratch_low, 0), (scratch_high, 16)] {
            if signed {
                self.sbfx_w(out, source, lsb, 8);
            } else {
                self.ubfx_w(out, source, lsb, 8);
            }
        }
        if let Some(base) = add {
            self.add_w(scratch_low, scratch_low, base, shift::LSL, 0);
            self.add_w(scratch_high, scratch_high, base, shift::LSR, 16);
        }
        self.bfi_w(scratch_low, scratch_high, 16, 16);
        self.mov_w(rd, scratch_low);
    }

    /// sxtw xd, wn
    pub fn sxtw_x(&mut self, rd: Reg, rn: Reg) {
        self.sbfm_x(rd, rn, 0, 31);
    }

    // ---- multiply / divide / bit tricks ----

    pub fn madd_w(&mut self, rd: Reg, rn: Reg, rm: Reg, ra: Reg) {
        self.emit(0x1B00_0000 | (rm << 16) | (ra << 10) | (rn << 5) | rd);
    }

    pub fn msub_w(&mut self, rd: Reg, rn: Reg, rm: Reg, ra: Reg) {
        self.emit(0x1B00_8000 | (rm << 16) | (ra << 10) | (rn << 5) | rd);
    }

    pub fn mul_w(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.madd_w(rd, rn, rm, ZR);
    }

    /// xd = xa + sext(wn) * sext(wm)
    pub fn smaddl(&mut self, rd: Reg, rn: Reg, rm: Reg, ra: Reg) {
        self.emit(0x9B20_0000 | (rm << 16) | (ra << 10) | (rn << 5) | rd);
    }

    /// xd = xa + zext(wn) * zext(wm)
    pub fn umaddl(&mut self, rd: Reg, rn: Reg, rm: Reg, ra: Reg) {
        self.emit(0x9BA0_0000 | (rm << 16) | (ra << 10) | (rn << 5) | rd);
    }

    pub fn udiv_w(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x1AC0_0800 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn sdiv_w(&mut self, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(0x1AC0_0C00 | (rm << 16) | (rn << 5) | rd);
    }

    pub fn clz_w(&mut self, rd: Reg, rn: Reg) {
        self.emit(0x5AC0_1000 | (rn << 5) | rd);
    }

    pub fn rbit_w(&mut self, rd: Reg, rn: Reg) {
        self.emit(0x5AC0_0000 | (rn << 5) | rd);
    }

    pub fn rev_w(&mut self, rd: Reg, rn: Reg) {
        self.emit(0x5AC0_0800 | (rn << 5) | rd);
    }

    pub fn rev16_w(&mut self, rd: Reg, rn: Reg) {
        self.emit(0x5AC0_0400 | (rn << 5) | rd);
    }

    // ---- memory: guest accesses are [x20 (memory base), w(address), uxtw] ----

    fn mem_reg(&mut self, base: u32, rt: Reg, rn: Reg, rm: Reg) {
        // option = UXTW (010), S = 0
        self.emit(base | (rm << 16) | (0b010 << 13) | (rn << 5) | rt);
    }

    pub fn ldr_w_uxtw(&mut self, rt: Reg, rn: Reg, rm: Reg) {
        self.mem_reg(0xB860_0800, rt, rn, rm);
    }

    pub fn store_w_uxtw(&mut self, rt: Reg, rn: Reg, rm: Reg) {
        self.mem_reg(0xB820_0800, rt, rn, rm);
    }

    pub fn ldrb_w_uxtw(&mut self, rt: Reg, rn: Reg, rm: Reg) {
        self.mem_reg(0x3860_0800, rt, rn, rm);
    }

    pub fn strb_w_uxtw(&mut self, rt: Reg, rn: Reg, rm: Reg) {
        self.mem_reg(0x3820_0800, rt, rn, rm);
    }

    pub fn ldrh_w_uxtw(&mut self, rt: Reg, rn: Reg, rm: Reg) {
        self.mem_reg(0x7860_0800, rt, rn, rm);
    }

    pub fn strh_w_uxtw(&mut self, rt: Reg, rn: Reg, rm: Reg) {
        self.mem_reg(0x7820_0800, rt, rn, rm);
    }

    pub fn ldrsb_w_uxtw(&mut self, rt: Reg, rn: Reg, rm: Reg) {
        self.mem_reg(0x38E0_0800, rt, rn, rm);
    }

    pub fn ldrsh_w_uxtw(&mut self, rt: Reg, rn: Reg, rm: Reg) {
        self.mem_reg(0x78E0_0800, rt, rn, rm);
    }

    pub fn ldr_x_uxtw(&mut self, rt: Reg, rn: Reg, rm: Reg) {
        self.mem_reg(0xF860_0800, rt, rn, rm);
    }

    pub fn store_x_uxtw(&mut self, rt: Reg, rn: Reg, rm: Reg) {
        self.mem_reg(0xF820_0800, rt, rn, rm);
    }

    /// ldr x, [xn, xm] (no extend: for host tables)
    pub fn ldr_x_reg(&mut self, rt: Reg, rn: Reg, rm: Reg) {
        self.emit(0xF860_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// ldr x, [xn, xm, lsl #3] (entry xm of a table of 64-bit words)
    pub fn ldr_x_lsl3(&mut self, rt: Reg, rn: Reg, rm: Reg) {
        self.emit(0xF860_7800 | (rm << 16) | (rn << 5) | rt);
    }

    // ---- memory: host structures at [xn, #offset] ----

    pub fn ldr_w_off(&mut self, rt: Reg, rn: Reg, offset: u32) {
        debug_assert!(offset.is_multiple_of(4) && offset / 4 < 4096);
        self.emit(0xB940_0000 | ((offset / 4) << 10) | (rn << 5) | rt);
    }

    pub fn store_w_off(&mut self, rt: Reg, rn: Reg, offset: u32) {
        debug_assert!(offset.is_multiple_of(4) && offset / 4 < 4096);
        self.emit(0xB900_0000 | ((offset / 4) << 10) | (rn << 5) | rt);
    }

    pub fn ldr_x_off(&mut self, rt: Reg, rn: Reg, offset: u32) {
        debug_assert!(offset.is_multiple_of(8) && offset / 8 < 4096);
        self.emit(0xF940_0000 | ((offset / 8) << 10) | (rn << 5) | rt);
    }

    pub fn store_x_off(&mut self, rt: Reg, rn: Reg, offset: u32) {
        debug_assert!(offset.is_multiple_of(8) && offset / 8 < 4096);
        self.emit(0xF900_0000 | ((offset / 8) << 10) | (rn << 5) | rt);
    }

    pub fn ldp_w_off(&mut self, rt: Reg, rt2: Reg, rn: Reg, offset: u32) {
        debug_assert!(offset.is_multiple_of(4) && offset / 4 < 64);
        self.emit(0x2940_0000 | ((offset / 4) << 15) | (rt2 << 10) | (rn << 5) | rt);
    }

    pub fn stp_w_off(&mut self, rt: Reg, rt2: Reg, rn: Reg, offset: u32) {
        debug_assert!(offset.is_multiple_of(4) && offset / 4 < 64);
        self.emit(0x2900_0000 | ((offset / 4) << 15) | (rt2 << 10) | (rn << 5) | rt);
    }

    pub fn ldp_quad_off(&mut self, rt: Reg, rt2: Reg, rn: Reg, offset: u32) {
        debug_assert!(offset.is_multiple_of(16) && offset / 16 < 64);
        self.emit(0xAD40_0000 | ((offset / 16) << 15) | (rt2 << 10) | (rn << 5) | rt);
    }

    pub fn stp_quad_off(&mut self, rt: Reg, rt2: Reg, rn: Reg, offset: u32) {
        debug_assert!(offset.is_multiple_of(16) && offset / 16 < 64);
        self.emit(0xAD00_0000 | ((offset / 16) << 15) | (rt2 << 10) | (rn << 5) | rt);
    }

    /// stp xt, xt2, [sp, #-16]!
    pub fn push_pair_x(&mut self, rt: Reg, rt2: Reg) {
        self.emit(0xA9BF_0000 | (rt2 << 10) | (SP << 5) | rt);
    }

    /// ldp xt, xt2, [sp], #16
    pub fn pop_pair_x(&mut self, rt: Reg, rt2: Reg) {
        self.emit(0xA8C1_0000 | (rt2 << 10) | (SP << 5) | rt);
    }

    /// stp dt, dt2, [sp, #-16]!
    pub fn push_pair_double(&mut self, rt: Reg, rt2: Reg) {
        self.emit(0x6DBF_0000 | (rt2 << 10) | (SP << 5) | rt);
    }

    /// ldp dt, dt2, [sp], #16
    pub fn pop_pair_double(&mut self, rt: Reg, rt2: Reg) {
        self.emit(0x6CC1_0000 | (rt2 << 10) | (SP << 5) | rt);
    }
}
