use alloc::vec;
use core::fmt;

use super::temp_phys;
use crate::ir::{Opcode, Operand, Program, SpecialReg, Term};
use crate::ra::AllocResult;

fn op_name(op: Opcode) -> &'static str {
    match op {
        Opcode::SBranch => "s_branch",
        Opcode::SBarrier => "s_barrier",
        Opcode::SLoadDword => "s_load_dword",
        Opcode::SAddI32 => "s_add_i32",
        Opcode::SAndB32 => "s_and_b32",
        Opcode::SOrB32 => "s_or_b32",
        Opcode::SXorB32 => "s_xor_b32",
        Opcode::SMulI32 => "s_mul_i32",
        Opcode::SLshlB32 => "s_lshl_b32",
        Opcode::SCmp => "s_cmp",
        Opcode::SCbranchScc0 => "s_cbranch_scc0",
        Opcode::SCbranchScc1 => "s_cbranch_scc1",
        Opcode::VMacF32 => "v_mac_f32",
        Opcode::VCndmaskB32 => "v_cndmask_b32",
        Opcode::VCmp => "v_cmp",
        Opcode::BufferLoadFormatX => "buffer_load_format_x",
        Opcode::InterpMov => "interp_mov",
        _ => op.ir_dump_name().unwrap_or("op?"),
    }
}

struct CfgOperand<'a>(Operand, &'a AllocResult);

impl fmt::Display for CfgOperand<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Operand::None => f.write_str("-"),
            Operand::Temp { id, class } => {
                let letter = class.letter();
                let phys = temp_phys(self.1, class, id);
                write!(f, "T{letter}{id}@{letter}{phys}")
            }
            Operand::Fixed { phys, class } => {
                let letter = class.letter();
                write!(f, "F{letter}{phys}@{letter}{phys}")
            }
            Operand::ImmI32(value) => write!(f, "I{value:08x}"),
            Operand::ImmF32(value) => write!(f, "I{:08x}", value.to_bits()),
            Operand::Special(reg) => f.write_str(match reg {
                SpecialReg::M0 => "SPEC:m0",
                SpecialReg::Vcc => "SPEC:vcc",
                SpecialReg::Exec => "SPEC:exec",
                SpecialReg::Scc => "SPEC:scc",
            }),
        }
    }
}

// lg1xx_aco_assembler.cpp:588-688 prints sizes and indices as unsigned int.
fn dump_index(value: usize) -> usize {
    value & 0xffff_ffff
}

pub(super) fn dump(
    prog: &Program,
    alloc: &AllocResult,
    block_off: &[u32],
    pc: u32,
    log: &mut dyn FnMut(fmt::Arguments<'_>),
) {
    log(format_args!(
        "[dbg-cfg] header nblocks={} nsgpr={} nvgpr={}\n",
        dump_index(prog.blocks.len()),
        alloc.num_sgprs,
        alloc.num_vgprs
    ));
    for (bi, (block, &off)) in prog.blocks.iter().zip(block_off).enumerate() {
        let term = block.term;
        let (kind, top) = match term.kind {
            Term::Fallthrough => ("fall", "-"),
            Term::Branch => ("branch", op_name(Opcode::SBranch)),
            Term::CBranch if term.opcode == Opcode::SCbranchScc1 => {
                ("cbranch_scc1", op_name(Opcode::SCbranchScc1))
            }
            Term::CBranch => ("cbranch_scc0", op_name(Opcode::SCbranchScc0)),
        };
        let mut target = -1;
        let mut imm16 = 0;
        if term.kind != Term::Fallthrough {
            // INFALLIBLE: a u32 block id fits usize on both supported targets.
            let idx = usize::try_from(term.target).unwrap_or(usize::MAX);
            if let Some(&dest) = block_off.get(idx) {
                let next = block_off.get(bi + 1).copied().unwrap_or(pc);
                target = i32::from_ne_bytes(term.target.to_ne_bytes());
                imm16 = i32::from_ne_bytes(dest.wrapping_sub(next).to_ne_bytes());
            }
        }
        let bi = dump_index(bi);
        let words = dump_index(block.instructions.len());
        log(format_args!(
            "[dbg-cfg] block b={bi} off={off} words={words} term={kind} top={top} target={target} imm16={imm16}\n"
        ));
        for (ii, ins) in block.instructions.iter().enumerate() {
            let ii = dump_index(ii);
            let op = ins.opcode;
            let dst = CfgOperand(ins.dst, alloc);
            let [s0, s1, s2, s3] = ins.src.map(|src| CfgOperand(src, alloc));
            let [aux0, aux1, aux2, aux3] = ins.aux;
            log(format_args!(
                "[dbg-cfg] insn b={bi} i={ii} op={} dwdst={} dws0={} dws1={} \
                 dst={dst} src0={s0} src1={s1} src2={s2} src3={s3} aux={aux0},{aux1},{aux2},{aux3}\n",
                op_name(op),
                op.dst_width(),
                op.src_width(0),
                op.src_width(1)
            ));
        }
    }
    if !verify(prog, log) {
        log(format_args!("[dbg-cfg][verify] CFG 结构违规（见上）\n"));
    }
}

fn verify(prog: &Program, log: &mut dyn FnMut(fmt::Arguments<'_>)) -> bool {
    let mut ok = true;
    let mut reach = vec![false; prog.blocks.len()];
    if let Some(first) = reach.first_mut() {
        *first = true;
    }
    // lg1xx_aco_assembler.cpp:645-688 counts edges even from unreachable blocks.
    for (bi, block) in prog.blocks.iter().enumerate() {
        let id = dump_index(bi);
        let term = block.term;
        if term.kind != Term::Fallthrough {
            // INFALLIBLE: a u32 block id fits usize on both supported targets.
            let idx = usize::try_from(term.target).unwrap_or(usize::MAX);
            if let Some(target) = reach.get_mut(idx) {
                *target = true;
            } else {
                log(format_args!(
                    "[dbg-cfg][verify] block {id} term 目标越界 {}\n",
                    term.target
                ));
                ok = false;
            }
        }
        if term.kind == Term::Branch {
            continue;
        }
        if let Some(next) = reach.get_mut(bi + 1) {
            *next = true;
        } else if term.kind == Term::CBranch {
            log(format_args!(
                "[dbg-cfg][verify] block {id} 是 CBranch 但无 fall-through 后继\n"
            ));
            ok = false;
        } else if block
            .instructions
            .last()
            .is_some_and(|ins| ins.opcode != Opcode::SEndpgm)
        {
            log(format_args!(
                "[dbg-cfg][verify] block {id} 是最后一块但既不 fall-through 也不以 s_endpgm 结束\n"
            ));
            ok = false;
        }
    }
    for (bi, reached) in reach.into_iter().enumerate() {
        if !reached {
            let id = dump_index(bi);
            log(format_args!("[dbg-cfg][verify] block {id} 不可达\n"));
            ok = false;
        }
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{RegClass, Terminator};
    use alloc::string::{String, ToString};
    use core::fmt::Write;

    #[test]
    fn cfg_target() {
        let mut prog = Program::default();
        let first = prog.add_block();
        prog.blocks[first].term = Terminator {
            kind: Term::Branch,
            opcode: Opcode::SBranch,
            target: 1,
        };
        let mut log = String::new();
        assert!(!verify(&prog, &mut |line| log
            .write_fmt(line)
            .expect("write CFG")));
        assert_eq!(log, "[dbg-cfg][verify] block 0 term 目标越界 1\n");

        log.clear();
        let _ = prog.add_block();
        assert!(verify(&prog, &mut |line| log
            .write_fmt(line)
            .expect("write CFG")));
        assert_eq!(log, "");
    }

    #[test]
    fn cfg_operands() {
        assert_eq!(dump_index(usize::MAX), 0xffff_ffff);
        assert_eq!(dump_index(0x1_0000_0000), 0);
        let alloc = AllocResult {
            sgpr: vec![],
            vgpr: vec![512],
            num_sgprs: 0,
            num_vgprs: 0,
            linear_peaks: None,
        };
        let missing = Operand::Temp {
            id: 99,
            class: RegClass::Sgpr,
        };
        let wide = Operand::Temp {
            id: 0,
            class: RegClass::Vgpr,
        };
        let render = |op| CfgOperand(op, &alloc).to_string();
        assert_eq!(render(Operand::ImmI32(-1)), "Iffffffff");
        assert_eq!(render(missing), "Ts99@s0");
        assert_eq!(render(Operand::Special(SpecialReg::Scc)), "SPEC:scc");
        assert_eq!(render(wide), "Tv0@v512");
    }

    #[test]
    fn cfg_names() {
        for (op, expected) in [
            (Opcode::SBranch, "s_branch"),
            (Opcode::SBarrier, "s_barrier"),
            (Opcode::SLoadDword, "s_load_dword"),
            (Opcode::SAddI32, "s_add_i32"),
            (Opcode::SAndB32, "s_and_b32"),
            (Opcode::SOrB32, "s_or_b32"),
            (Opcode::SXorB32, "s_xor_b32"),
            (Opcode::SMulI32, "s_mul_i32"),
            (Opcode::SLshlB32, "s_lshl_b32"),
            (Opcode::SCmp, "s_cmp"),
            (Opcode::SCbranchScc0, "s_cbranch_scc0"),
            (Opcode::SCbranchScc1, "s_cbranch_scc1"),
            (Opcode::VMacF32, "v_mac_f32"),
            (Opcode::VCndmaskB32, "v_cndmask_b32"),
            (Opcode::VCmp, "v_cmp"),
            (Opcode::BufferLoadFormatX, "buffer_load_format_x"),
            (Opcode::InterpMov, "interp_mov"),
        ] {
            assert_eq!(op.ir_dump_name(), None);
            assert_eq!(op_name(op), expected);
        }
        assert_eq!(op_name(Opcode::SEndpgm), "s_endpgm");
        assert_eq!(op_name(Opcode::SAndn2B64), "op?");
    }
}
