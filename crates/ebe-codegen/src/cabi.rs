//! The C calling convention for `extern "C"` functions that take or return structs.
//!
//! Cranelift signatures only know scalars, so a struct has to be spelled out the way the
//! platform's C ABI places it: in one or more registers, as a pointer to a copy, or as a copy
//! on the stack. Where a struct lands depends on the registers earlier arguments used, so a
//! whole signature is classified at once. This module is pure (no Cranelift module or
//! compiler state) so every target can be tested on any host.

use cranelift_codegen::ir::{AbiParam, ArgumentPurpose, Signature, Type, types};
use cranelift_codegen::isa::CallConv;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CTarget {
    /// AAPCS64 with Apple's changes (arguments on the stack are packed).
    Aarch64Apple,
    /// AAPCS64 as used on Linux.
    Aarch64,
    /// x86-64 System V (Linux, macOS).
    X64SysV,
    /// The Microsoft x64 convention (Windows).
    X64Win,
    /// WebAssembly (Emscripten). Only the LLVM backend targets it, so a compiler built
    /// without LLVM never names it.
    #[cfg_attr(not(feature = "llvm"), allow(dead_code))]
    Wasm,
}

/// A scalar somewhere inside a struct.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leaf {
    /// Integer, `bool`, `char` or pointer of this many bytes.
    Int(u8),
    F32,
    F64,
}

impl Leaf {
    pub(crate) fn size(self) -> u64 {
        match self {
            Leaf::Int(n) => n as u64,
            Leaf::F32 => 4,
            Leaf::F64 => 8,
        }
    }
}

/// A struct reduced to its scalars and their byte offsets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flat {
    pub size: u64,
    pub align: u64,
    pub leaves: Vec<(u64, Leaf)>,
}

/// One parameter or the return value, as the classifier sees it.
#[derive(Debug, Clone)]
pub enum CTy {
    /// Nothing is passed (`()` or a diverging function's return).
    Void,
    Int(AbiParam),
    Float(AbiParam),
    Struct(Flat),
}

/// Part of a struct that travels as one value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece {
    pub offset: u32,
    /// `I64`, `F32` or `F64`.
    pub ty: Type,
    /// How many bytes at `offset` belong to the struct. Less than the width of `ty` for the
    /// tail of a struct whose size is not a multiple of eight.
    pub bytes: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ArgAbi {
    Skip,
    Scalar(AbiParam),
    /// Passed as separate values. `pad` are throw-away values that come first: they use up
    /// the registers the C ABI leaves empty when a struct has to go to the stack as a whole.
    Direct {
        pad: Vec<Type>,
        pieces: Vec<Piece>,
    },
    /// Passed as a pointer to a copy made by the caller.
    IndirectCopy,
    /// Copied onto the stack by value; the size is rounded up to eight bytes.
    StackCopy(u32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum RetAbi {
    Void,
    Scalar(AbiParam),
    Direct(Vec<Piece>),
    /// Written through a pointer the caller passes.
    Sret,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CSig {
    pub ret: RetAbi,
    pub args: Vec<ArgAbi>,
}

impl CSig {
    pub fn signature(&self, call_conv: CallConv, ptr: Type) -> Signature {
        let mut sig = Signature::new(call_conv);
        match &self.ret {
            RetAbi::Void => {}
            RetAbi::Scalar(p) => sig.returns.push(*p),
            RetAbi::Direct(pieces) => {
                sig.returns.extend(pieces.iter().map(|p| AbiParam::new(p.ty)));
            }
            RetAbi::Sret => sig.params.push(AbiParam::special(ptr, ArgumentPurpose::StructReturn)),
        }
        for arg in &self.args {
            match arg {
                ArgAbi::Skip => {}
                ArgAbi::Scalar(p) => sig.params.push(*p),
                ArgAbi::Direct { pad, pieces } => {
                    sig.params.extend(pad.iter().map(|t| AbiParam::new(*t)));
                    sig.params.extend(pieces.iter().map(|p| AbiParam::new(p.ty)));
                }
                ArgAbi::IndirectCopy => sig.params.push(AbiParam::new(ptr)),
                ArgAbi::StackCopy(size) => {
                    sig.params.push(AbiParam::special(ptr, ArgumentPurpose::StructArgument(*size)));
                }
            }
        }
        sig
    }
}

pub fn classify(target: CTarget, params: &[CTy], ret: &CTy) -> CSig {
    match target {
        CTarget::Aarch64Apple => aarch64(params, ret, true),
        CTarget::Aarch64 => aarch64(params, ret, false),
        CTarget::X64SysV => x64_sysv(params, ret),
        CTarget::X64Win => x64_win(params, ret),
        CTarget::Wasm => unreachable!("Cranelift does not generate WebAssembly"),
    }
}

/// The Microsoft x64 convention: a struct of 1, 2, 4 or 8 bytes travels as one integer of
/// that size, floats inside it or not; any other struct as a pointer to a copy the caller
/// makes, and comes back through a pointer the caller passes. Every argument takes the next of
/// four positional slots whatever its kind, which the Cranelift convention itself places.
fn x64_win(params: &[CTy], ret: &CTy) -> CSig {
    let whole = |flat: &Flat| {
        matches!(flat.size, 1 | 2 | 4 | 8)
            .then(|| vec![Piece { offset: 0, ty: types::I64, bytes: flat.size as u8 }])
    };
    let ret_abi = match ret {
        CTy::Void => RetAbi::Void,
        CTy::Int(p) | CTy::Float(p) => RetAbi::Scalar(*p),
        CTy::Struct(flat) => whole(flat).map_or(RetAbi::Sret, RetAbi::Direct),
    };
    let args = params
        .iter()
        .map(|param| match param {
            CTy::Void => ArgAbi::Skip,
            CTy::Int(p) | CTy::Float(p) => ArgAbi::Scalar(*p),
            CTy::Struct(flat) => whole(flat)
                .map_or(ArgAbi::IndirectCopy, |pieces| ArgAbi::Direct { pad: Vec::new(), pieces }),
        })
        .collect();
    CSig { ret: ret_abi, args }
}

/// `I64` pieces covering a struct of at most 16 bytes.
fn int_pieces(flat: &Flat) -> Vec<Piece> {
    (0..flat.size.div_ceil(8))
        .map(|i| Piece {
            offset: (i * 8) as u32,
            ty: types::I64,
            bytes: (flat.size - i * 8).min(8) as u8,
        })
        .collect()
}

/// A homogeneous floating-point aggregate: one to four floats of a single type.
pub(crate) fn hfa(flat: &Flat) -> Option<Leaf> {
    let first = flat.leaves.first()?.1;
    let homogeneous = matches!(first, Leaf::F32 | Leaf::F64)
        && flat.leaves.len() <= 4
        && flat.leaves.iter().all(|(_, leaf)| *leaf == first)
        // no padding between or after the members
        && flat.size == first.size() * flat.leaves.len() as u64;
    homogeneous.then_some(first)
}

fn float_ty(leaf: Leaf) -> Type {
    if leaf == Leaf::F32 { types::F32 } else { types::F64 }
}

fn aarch64(params: &[CTy], ret: &CTy, apple: bool) -> CSig {
    const REGS: usize = 8;
    let ret_abi = match ret {
        CTy::Void => RetAbi::Void,
        CTy::Int(p) | CTy::Float(p) => RetAbi::Scalar(*p),
        CTy::Struct(flat) => match hfa(flat) {
            Some(base) => RetAbi::Direct(
                flat.leaves
                    .iter()
                    .map(|(off, _)| Piece {
                        offset: *off as u32,
                        ty: float_ty(base),
                        bytes: base.size() as u8,
                    })
                    .collect(),
            ),
            None if flat.size <= 16 => RetAbi::Direct(int_pieces(flat)),
            // the pointer travels in x8 and uses no argument register
            None => RetAbi::Sret,
        },
    };
    let mut ngrn = 0;
    let mut nsrn = 0;
    let mut args = Vec::with_capacity(params.len());
    for param in params {
        args.push(match param {
            CTy::Void => ArgAbi::Skip,
            CTy::Int(p) => {
                ngrn = (ngrn + 1).min(REGS);
                ArgAbi::Scalar(*p)
            }
            CTy::Float(p) => {
                nsrn = (nsrn + 1).min(REGS);
                ArgAbi::Scalar(*p)
            }
            CTy::Struct(flat) => {
                if let Some(base) = hfa(flat) {
                    let n = flat.leaves.len();
                    let ty = float_ty(base);
                    if nsrn + n <= REGS {
                        nsrn += n;
                        let pieces = flat
                            .leaves
                            .iter()
                            .map(|(off, _)| Piece {
                                offset: *off as u32,
                                ty,
                                bytes: base.size() as u8,
                            })
                            .collect();
                        ArgAbi::Direct { pad: Vec::new(), pieces }
                    } else {
                        // The whole struct goes to the stack and the remaining float
                        // registers stay unused.
                        let pad = vec![types::F64; REGS - nsrn];
                        nsrn = REGS;
                        let pieces = if apple || base == Leaf::F64 {
                            // stack arguments are packed at their natural size
                            flat.leaves
                                .iter()
                                .map(|(off, _)| Piece {
                                    offset: *off as u32,
                                    ty,
                                    bytes: base.size() as u8,
                                })
                                .collect()
                        } else {
                            // every stack argument occupies eight bytes: send the floats in
                            // pairs, as the raw bits of a double
                            (0..flat.size.div_ceil(8))
                                .map(|i| {
                                    let bytes = (flat.size - i * 8).min(8) as u8;
                                    Piece {
                                        offset: (i * 8) as u32,
                                        ty: if bytes == 8 { types::F64 } else { types::F32 },
                                        bytes,
                                    }
                                })
                                .collect()
                        };
                        ArgAbi::Direct { pad, pieces }
                    }
                } else if flat.size <= 16 {
                    let pieces = int_pieces(flat);
                    if ngrn + pieces.len() <= REGS {
                        ngrn += pieces.len();
                        ArgAbi::Direct { pad: Vec::new(), pieces }
                    } else {
                        let pad = vec![types::I64; REGS - ngrn];
                        ngrn = REGS;
                        ArgAbi::Direct { pad, pieces }
                    }
                } else {
                    ngrn = (ngrn + 1).min(REGS);
                    ArgAbi::IndirectCopy
                }
            }
        });
    }
    CSig { ret: ret_abi, args }
}

/// The pieces of a struct of at most 16 bytes under System V: one per eightbyte, in an
/// integer register when the eightbyte holds any integer, otherwise in an SSE register.
fn sysv_pieces(flat: &Flat) -> Vec<Piece> {
    (0..flat.size.div_ceil(8))
        .map(|i| {
            let start = i * 8;
            let inside: Vec<&(u64, Leaf)> =
                flat.leaves.iter().filter(|(off, _)| *off >= start && *off < start + 8).collect();
            let bytes = (flat.size - start).min(8) as u8;
            let sse = !inside.is_empty() && inside.iter().all(|(_, l)| !matches!(l, Leaf::Int(_)));
            let ty = if !sse {
                types::I64
            } else if inside.len() == 1 && inside[0].1 == Leaf::F32 && inside[0].0 == start {
                types::F32
            } else {
                // a double, or two floats travelling as the raw bits of one
                types::F64
            };
            let bytes = if ty == types::F32 { 4 } else { bytes };
            Piece { offset: start as u32, ty, bytes }
        })
        .collect()
}

fn x64_sysv(params: &[CTy], ret: &CTy) -> CSig {
    const GPRS: usize = 6;
    const SSES: usize = 8;
    let mut gpr = 0;
    let mut sse = 0;
    let ret_abi = match ret {
        CTy::Void => RetAbi::Void,
        CTy::Int(p) | CTy::Float(p) => RetAbi::Scalar(*p),
        CTy::Struct(flat) if flat.size <= 16 => RetAbi::Direct(sysv_pieces(flat)),
        CTy::Struct(_) => {
            // the pointer is the first integer argument
            gpr = 1;
            RetAbi::Sret
        }
    };
    let mut args = Vec::with_capacity(params.len());
    for param in params {
        args.push(match param {
            CTy::Void => ArgAbi::Skip,
            CTy::Int(p) => {
                gpr = (gpr + 1).min(GPRS);
                ArgAbi::Scalar(*p)
            }
            CTy::Float(p) => {
                sse = (sse + 1).min(SSES);
                ArgAbi::Scalar(*p)
            }
            CTy::Struct(flat) => {
                let memory = ArgAbi::StackCopy(flat.size.div_ceil(8) as u32 * 8);
                if flat.size > 16 {
                    memory
                } else {
                    let pieces = sysv_pieces(flat);
                    let ints = pieces.iter().filter(|p| p.ty == types::I64).count();
                    let floats = pieces.len() - ints;
                    if gpr + ints <= GPRS && sse + floats <= SSES {
                        gpr += ints;
                        sse += floats;
                        ArgAbi::Direct { pad: Vec::new(), pieces }
                    } else {
                        // all or nothing: the struct goes to the stack and the registers
                        // stay available for later arguments
                        memory
                    }
                }
            }
        });
    }
    CSig { ret: ret_abi, args }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(size: u64, align: u64, leaves: &[(u64, Leaf)]) -> CTy {
        CTy::Struct(Flat { size, align, leaves: leaves.to_vec() })
    }
    fn int() -> CTy {
        CTy::Int(AbiParam::new(types::I64))
    }
    fn float() -> CTy {
        CTy::Float(AbiParam::new(types::F32))
    }
    fn color() -> CTy {
        st(4, 1, &[(0, Leaf::Int(1)), (1, Leaf::Int(1)), (2, Leaf::Int(1)), (3, Leaf::Int(1))])
    }
    fn vec2() -> CTy {
        st(8, 4, &[(0, Leaf::F32), (4, Leaf::F32)])
    }
    fn vec3() -> CTy {
        st(12, 4, &[(0, Leaf::F32), (4, Leaf::F32), (8, Leaf::F32)])
    }
    fn rect() -> CTy {
        st(16, 4, &[(0, Leaf::F32), (4, Leaf::F32), (8, Leaf::F32), (12, Leaf::F32)])
    }
    fn texture() -> CTy {
        st(
            20,
            4,
            &[
                (0, Leaf::Int(4)),
                (4, Leaf::Int(4)),
                (8, Leaf::Int(4)),
                (12, Leaf::Int(4)),
                (16, Leaf::Int(4)),
            ],
        )
    }
    fn long_double() -> CTy {
        st(16, 8, &[(0, Leaf::Int(8)), (8, Leaf::F64)])
    }

    /// Render the Cranelift parameter types, `sret`/`sarg` marked.
    fn shape(target: CTarget, params: &[CTy], ret: &CTy) -> String {
        let sig = classify(target, params, ret).signature(CallConv::SystemV, types::I64);
        let show = |p: &AbiParam| match p.purpose {
            ArgumentPurpose::StructReturn => "sret".to_string(),
            ArgumentPurpose::StructArgument(n) => format!("sarg{n}"),
            _ => p.value_type.to_string(),
        };
        let params: Vec<String> = sig.params.iter().map(show).collect();
        let returns: Vec<String> = sig.returns.iter().map(show).collect();
        format!("({}) -> ({})", params.join(" "), returns.join(" "))
    }

    const ALL: [CTarget; 4] =
        [CTarget::Aarch64Apple, CTarget::Aarch64, CTarget::X64SysV, CTarget::X64Win];

    #[test]
    fn windows_passes_small_power_of_two_structs_as_one_integer() {
        let w = CTarget::X64Win;
        assert_eq!(shape(w, &[color(), int()], &color()), "(i64 i64) -> (i64)");
        assert_eq!(shape(w, &[vec2()], &vec2()), "(i64) -> (i64)");
        assert_eq!(shape(w, &[vec3(), float()], &vec3()), "(sret i64 f32) -> ()");
        assert_eq!(shape(w, &[rect()], &CTy::Void), "(i64) -> ()");
        assert_eq!(shape(w, &[texture()], &long_double()), "(sret i64) -> ()");
    }

    #[test]
    fn small_integer_structs_travel_as_one_register() {
        for target in ALL {
            assert_eq!(shape(target, &[color()], &color()), "(i64) -> (i64)");
        }
    }

    #[test]
    fn float_structs() {
        for target in [CTarget::Aarch64Apple, CTarget::Aarch64] {
            assert_eq!(
                shape(target, &[vec2(), rect()], &rect()),
                "(f32 f32 f32 f32 f32 f32) -> (f32 f32 f32 f32)"
            );
            assert_eq!(shape(target, &[vec3()], &vec3()), "(f32 f32 f32) -> (f32 f32 f32)");
        }
        assert_eq!(
            shape(CTarget::X64SysV, &[vec2(), rect()], &rect()),
            "(f64 f64 f64) -> (f64 f64)"
        );
        assert_eq!(shape(CTarget::X64SysV, &[vec3()], &vec3()), "(f64 f32) -> (f64 f32)");
    }

    #[test]
    fn large_structs_go_through_memory() {
        for target in [CTarget::Aarch64Apple, CTarget::Aarch64] {
            assert_eq!(shape(target, &[texture(), int()], &texture()), "(sret i64 i64) -> ()");
        }
        assert_eq!(
            shape(CTarget::X64SysV, &[texture(), int()], &texture()),
            "(sret sarg24 i64) -> ()"
        );
    }

    #[test]
    fn mixed_eightbytes() {
        assert_eq!(
            shape(CTarget::X64SysV, &[long_double()], &long_double()),
            "(i64 f64) -> (i64 f64)"
        );
        assert_eq!(
            shape(CTarget::Aarch64, &[long_double()], &long_double()),
            "(i64 i64) -> (i64 i64)"
        );
        // an int and a float sharing eight bytes are an integer eightbyte
        let int_float = st(8, 4, &[(0, Leaf::Int(4)), (4, Leaf::F32)]);
        assert_eq!(
            shape(CTarget::X64SysV, std::slice::from_ref(&int_float), &CTy::Void),
            "(i64) -> ()"
        );
        // four doubles are an HFA on arm64 and memory on x86-64
        let d4 = st(32, 8, &[(0, Leaf::F64), (8, Leaf::F64), (16, Leaf::F64), (24, Leaf::F64)]);
        assert_eq!(
            shape(CTarget::Aarch64Apple, std::slice::from_ref(&d4), &d4),
            "(f64 f64 f64 f64) -> (f64 f64 f64 f64)"
        );
        assert_eq!(shape(CTarget::X64SysV, std::slice::from_ref(&d4), &d4), "(sret sarg32) -> ()");
    }

    #[test]
    fn a_struct_that_does_not_fit_goes_to_the_stack_whole() {
        // arm64: six floats, then a three-float struct: v6 and v7 are skipped
        let mut params = vec![float(); 6];
        params.extend([vec3(), float()]);
        assert_eq!(
            shape(CTarget::Aarch64Apple, &params, &CTy::Void),
            "(f32 f32 f32 f32 f32 f32 f64 f64 f32 f32 f32 f32) -> ()"
        );
        // on Linux the stack copy is made of eight-byte slots
        assert_eq!(
            shape(CTarget::Aarch64, &params, &CTy::Void),
            "(f32 f32 f32 f32 f32 f32 f64 f64 f64 f32 f32) -> ()"
        );
        // arm64: seven integers, then a two-register struct: x7 is skipped
        let mut params = vec![int(); 7];
        params.extend([long_double(), int()]);
        assert_eq!(
            shape(CTarget::Aarch64Apple, &params, &CTy::Void),
            "(i64 i64 i64 i64 i64 i64 i64 i64 i64 i64 i64) -> ()"
        );
        // x86-64: the struct goes to memory and the later argument still gets a register
        let mut params = vec![int(); 6];
        params.extend([long_double(), float()]);
        assert_eq!(
            shape(CTarget::X64SysV, &params, &CTy::Void),
            "(i64 i64 i64 i64 i64 i64 sarg16 f32) -> ()"
        );
        let mut params = vec![float(); 7];
        params.extend([rect(), float()]);
        assert_eq!(
            shape(CTarget::X64SysV, &params, &CTy::Void),
            "(f32 f32 f32 f32 f32 f32 f32 sarg16 f32) -> ()"
        );
    }

    #[test]
    fn tails_record_their_valid_bytes() {
        let three_ints = st(12, 4, &[(0, Leaf::Int(4)), (4, Leaf::Int(4)), (8, Leaf::Int(4))]);
        let sig = classify(CTarget::Aarch64Apple, std::slice::from_ref(&three_ints), &CTy::Void);
        let ArgAbi::Direct { pieces, .. } = &sig.args[0] else { panic!("{sig:?}") };
        assert_eq!(
            pieces.iter().map(|p| (p.offset, p.bytes)).collect::<Vec<_>>(),
            vec![(0, 8), (8, 4)]
        );
        let sig = classify(CTarget::X64SysV, &[color()], &CTy::Void);
        let ArgAbi::Direct { pieces, .. } = &sig.args[0] else { panic!("{sig:?}") };
        assert_eq!(pieces[0].bytes, 4);
    }
}
