//! How each function is built, and the work done on its MIR between monomorphisation and
//! code generation.
//!
//! Every function a unit compiles carries a [FnConfig]: how much the code generator
//! optimises it, what `debug_assertions()` says inside it, and whether its indexing is
//! checked. A build profile gives the default; a package's profile settings and a
//! function's own attributes change it. The configuration is part of what an object is
//! cached by, so a change to one package's settings recompiles only that package's objects.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use ebe_sema::hir::{AtomicOp, BinOp, IntOp, UnOp};
use ebe_sema::scope::Env;
use ebe_sema::ty::{DefId, Ty};

use crate::glue::GlueLang;
use crate::mir::{
    Block, BlockIdx, Body, Callee, Const, LocalDecl, LocalIdx, Operand, Place, Rvalue, Stmt, Term,
    operand_ty,
};

/// How much the code generator optimises a function.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OptLevel {
    /// As written: soonest to compile and to follow in a debugger.
    #[default]
    None,
    /// For speed.
    Speed,
    /// For speed, without making the code larger.
    Size,
}

impl OptLevel {
    pub fn name(self) -> &'static str {
        match self {
            OptLevel::None => "none",
            OptLevel::Speed => "speed",
            OptLevel::Size => "size",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "none" => OptLevel::None,
            "speed" => OptLevel::Speed,
            "size" => OptLevel::Size,
            _ => return None,
        })
    }
}

/// What a function records about itself as it runs, for coverage and the call profiler.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Instrument {
    #[default]
    None,
    /// How many times each block of the function ran, in counters of its own (see
    /// [counter_symbol]), which the program writes out as it ends.
    Coverage,
    /// Record monotonic enter/exit timestamps per call (`ebe run --trace`, `ebe test --trace`).
    Trace,
}

impl Instrument {
    pub fn name(self) -> &'static str {
        match self {
            Instrument::None => "none",
            Instrument::Coverage => "coverage",
            Instrument::Trace => "trace",
        }
    }
}

/// How one function is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FnConfig {
    pub opt: OptLevel,
    /// What `debug_assertions()` says inside the function.
    pub debug_assertions: bool,
    /// Whether indexing and slicing check their bounds.
    pub bounds_checks: bool,
    /// Whether `+`, `-`, `*` and negation of integers panic when the result does not fit.
    pub overflow_checks: bool,
    pub instrument: Instrument,
    /// What `development_build()` says: the same in every function of a program, so that
    /// turning a package's debug assertions off does not turn the debug allocator off.
    pub development: bool,
}

impl FnConfig {
    /// A development build's: unoptimised, with every check.
    pub const DEV: FnConfig = FnConfig {
        opt: OptLevel::None,
        debug_assertions: true,
        bounds_checks: true,
        overflow_checks: false,
        instrument: Instrument::None,
        development: true,
    };

    /// A release build's: optimised for speed, with bounds checks but not debug assertions.
    pub const RELEASE: FnConfig = FnConfig {
        opt: OptLevel::Speed,
        debug_assertions: false,
        bounds_checks: true,
        overflow_checks: false,
        instrument: Instrument::None,
        development: false,
    };

    /// The configuration as bytes, for what an object is cached by.
    pub fn key(&self) -> [u8; 6] {
        let instrument = match self.instrument {
            Instrument::None => 0,
            Instrument::Coverage => 1,
            Instrument::Trace => 2,
        };
        [
            self.opt as u8,
            self.debug_assertions as u8,
            self.bounds_checks as u8,
            self.overflow_checks as u8,
            instrument,
            self.development as u8,
        ]
    }
}

impl Default for FnConfig {
    fn default() -> Self {
        FnConfig::DEV
    }
}

/// The MIR the code generator gets for `body`, the function `symbol`, built as `config`
/// says: without the checks of indexing and slicing when `bounds_checks` is off, counting
/// its blocks when it is instrumented for coverage, and with its arithmetic checked when
/// `overflow_checks` is on. A function that is inlined keeps the checks it was prepared with.
pub fn prepare<'a>(
    body: &'a Body,
    symbol: &str,
    config: &FnConfig,
    lang: &GlueLang,
    env: &Env,
) -> Cow<'a, Body> {
    let mut body = Cow::Borrowed(body);
    if has_foldable_const_branch(&body, Some(config.debug_assertions), Some(config.development)) {
        fold_const_branches(body.to_mut(), Some(config.debug_assertions), Some(config.development));
    }
    if !config.bounds_checks {
        let panics: Vec<_> = [lang.panic_bounds, lang.panic_range].into_iter().flatten().collect();
        remove_bounds_checks(&mut body, &panics);
    }
    if let (Instrument::Coverage, Some(register)) = (config.instrument, lang.coverage_register) {
        count_blocks(body.to_mut(), symbol, register);
    }
    if let (Instrument::Trace, Some(enter), Some(exit)) =
        (config.instrument, lang.trace_enter, lang.trace_exit)
    {
        trace_calls(body.to_mut(), symbol, enter, exit);
    }
    // last: coverage has one counter for each block as monomorphisation left the body
    if let (true, Some(panic)) = (config.overflow_checks, lang.panic_overflow) {
        check_overflow(&mut body, panic, env);
    }
    body
}

/// The test that says whether `rvalue` overflows, when it is checked arithmetic on integers.
fn overflow_test(locals: &[LocalDecl], rvalue: &Rvalue, env: &Env) -> Option<Rvalue> {
    let copy = |op: &Operand| match op {
        Operand::Move(place) => Operand::Copy(place.clone()),
        op => op.clone(),
    };
    match rvalue {
        Rvalue::BinOp(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul), a, b) => {
            let ty = operand_ty(locals, a, env);
            let op = match op {
                BinOp::Add => IntOp::AddOverflows,
                BinOp::Sub => IntOp::SubOverflows,
                _ => IntOp::MulOverflows,
            };
            matches!(ty, Ty::Int(_)).then(|| Rvalue::Int { op, ty, args: vec![copy(a), copy(b)] })
        }
        Rvalue::UnOp(UnOp::Neg, a) => {
            let ty = operand_ty(locals, a, env);
            matches!(ty, Ty::Int(_)).then(|| {
                let zero = Operand::Const(Const::Int(0, ty.clone()));
                Rvalue::Int { op: IntOp::SubOverflows, ty, args: vec![zero, copy(a)] }
            })
        }
        _ => None,
    }
}

/// Put a test before each operation of checked arithmetic, and go to a panic when it says
/// the result does not fit. The block is split there: the operation and what follows it move
/// to a new block.
fn check_overflow(body: &mut Cow<Body>, panic: DefId, env: &Env) {
    let checked = |stmt: &Stmt, locals: &[LocalDecl]| match stmt {
        Stmt::Assign(_, rvalue) => overflow_test(locals, rvalue, env),
        _ => None,
    };
    let any =
        body.blocks.iter().any(|b| b.stmts.iter().any(|s| checked(s, &body.locals).is_some()));
    if !any {
        return;
    }
    let body = body.to_mut();
    for start in 0..body.blocks.len() {
        let stmts = std::mem::take(&mut body.blocks[start].stmts);
        let spans = std::mem::take(&mut body.blocks[start].spans);
        let term_span = body.blocks[start].term_span;
        let term = std::mem::replace(&mut body.blocks[start].term, Term::Unreachable);
        // the block that statements are added to
        let mut at = start;
        for (stmt, span) in stmts.into_iter().zip(spans) {
            if let Some(test) = checked(&stmt, &body.locals) {
                let flag = body.locals.len() as LocalIdx;
                let never = flag + 1;
                for ty in [Ty::Bool, Ty::Never] {
                    body.locals.push(LocalDecl { ty, name: None, span });
                }
                let fail = body.blocks.len() as BlockIdx;
                let next = fail + 1;
                let line = body.lines.line_of(span.0);
                let location = format!("{}:{line}", body.lines.file);
                body.blocks.push(Block {
                    stmts: Vec::new(),
                    spans: Vec::new(),
                    term: Term::Call {
                        callee: Callee::Fn(panic, Vec::new()),
                        args: vec![Operand::Const(Const::Str(location))],
                        dest: Place::local(never),
                        target: None,
                    },
                    term_span: span,
                });
                body.blocks.push(Block {
                    stmts: Vec::new(),
                    spans: Vec::new(),
                    term: Term::Unreachable,
                    term_span,
                });
                let block = &mut body.blocks[at];
                block.stmts.push(Stmt::Assign(Place::local(flag), test));
                block.spans.push(span);
                block.term = Term::Switch {
                    value: Operand::Copy(Place::local(flag)),
                    cases: vec![(0, next)],
                    default: fail,
                };
                block.term_span = span;
                at = next as usize;
            }
            body.blocks[at].stmts.push(stmt);
            body.blocks[at].spans.push(span);
        }
        body.blocks[at].term = term;
        body.blocks[at].term_span = term_span;
    }
}

/// Deterministic 63-bit FNV-1a ID for a linker symbol used by runtime call tracing. The top
/// bit is left clear: the recorder sets it to mark a return. Never 0.
pub fn trace_fn_id(symbol: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in symbol.as_bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let id = hash & (u64::MAX >> 1);
    if id == 0 { 1 } else { id }
}

/// Instrument a MIR body with `trace_enter(fn_id)` on entry and `trace_exit(fn_id)` before
/// every `Term::Return`.
fn trace_calls(body: &mut Body, symbol: &str, enter: DefId, exit: DefId) {
    if body.blocks.is_empty() {
        return;
    }
    let fn_id = trace_fn_id(symbol);
    let span = body.span;
    let unit = body.locals.len() as LocalIdx;
    body.locals.push(LocalDecl { ty: Ty::Unit, name: None, span });
    let id_arg = Operand::Const(Const::Int(fn_id as i128, Ty::U64));

    let moved = body.blocks.len() as BlockIdx;
    let entry_span = body.blocks[0].spans.first().copied().unwrap_or(body.blocks[0].term_span);
    let enter_block = Block {
        stmts: Vec::new(),
        spans: Vec::new(),
        term: Term::Call {
            callee: Callee::Fn(enter, Vec::new()),
            args: vec![id_arg.clone()],
            dest: Place::local(unit),
            target: Some(moved),
        },
        term_span: entry_span,
    };
    let orig_entry = std::mem::replace(&mut body.blocks[0], enter_block);
    body.blocks.push(orig_entry);
    for block in &mut body.blocks[1..] {
        successors_mut(&mut block.term, |target| {
            if *target == 0 {
                *target = moved;
            }
        });
    }

    let returns: Vec<usize> =
        (1..body.blocks.len()).filter(|&i| matches!(body.blocks[i].term, Term::Return)).collect();
    for i in returns {
        let term_span = body.blocks[i].term_span;
        let ret_block = body.blocks.len() as BlockIdx;
        body.blocks.push(Block {
            stmts: Vec::new(),
            spans: Vec::new(),
            term: Term::Return,
            term_span,
        });
        body.blocks[i].term = Term::Call {
            callee: Callee::Fn(exit, Vec::new()),
            args: vec![id_arg.clone()],
            dest: Place::local(unit),
            target: Some(ret_block),
        };
    }
}

/// The words ahead of a function's counters: whether it is registered with the runtime, the
/// counters registered before it, the address and length of its name, and how many
/// counters follow. Only the first is written by the code; `core::coverage_register` fills
/// in the rest.
pub const COUNTER_HEADER: u64 = 5;

/// The symbol of the counters of the function `symbol`: writable, as a `static`'s memory is.
pub fn counter_symbol(symbol: &str) -> String {
    format!("{}cov_{symbol}", crate::mir::STATIC_BLOCK_PREFIX)
}

/// How many `u64` words the counters of a function built with coverage take: the header,
/// and one for each block of its MIR as monomorphisation left it.
pub fn counter_words(body: &Body) -> u64 {
    COUNTER_HEADER + body.blocks.len() as u64
}

/// Count each run of each block: block `i` adds one to counter `i` before anything else it
/// does. A new entry block registers the counters with the runtime the first time the
/// function runs, then goes on to what was the entry, which is now the last block but one.
fn count_blocks(body: &mut Body, symbol: &str, register: DefId) {
    let counters = Operand::Const(Const::Counters(counter_symbol(symbol)));
    let blocks = body.blocks.len();
    let span = body.span;
    let first = body.locals.len() as LocalIdx;
    for ty in [Ty::ptr(Ty::U64), Ty::U64, Ty::Bool, Ty::Unit] {
        body.locals.push(LocalDecl { ty, name: None, span });
    }
    let (at, old, unregistered, nothing) = (first, first + 1, first + 2, first + 3);
    let int = |value: u64, ty: Ty| Operand::Const(Const::Int(value as i128, ty));
    for (i, block) in body.blocks.iter_mut().enumerate() {
        let span = block.spans.first().copied().unwrap_or(block.term_span);
        let count = [
            Stmt::Assign(
                Place::local(at),
                Rvalue::PtrOffset {
                    ptr: counters.clone(),
                    offset: int(COUNTER_HEADER + i as u64, Ty::USIZE),
                    elem: Ty::U64,
                },
            ),
            Stmt::Assign(
                Place::local(old),
                Rvalue::Atomic {
                    op: AtomicOp::Add,
                    ty: Ty::U64,
                    ptr: Operand::Copy(Place::local(at)),
                    args: vec![int(1, Ty::U64)],
                },
            ),
        ];
        block.stmts.splice(0..0, count);
        block.spans.splice(0..0, [span, span]);
    }
    let entry_span = body.blocks[0].spans.first().copied().unwrap_or(body.blocks[0].term_span);
    let (moved, registering) = (blocks as BlockIdx, blocks as BlockIdx + 1);
    let check = Block {
        stmts: vec![
            Stmt::Assign(
                Place::local(old),
                Rvalue::Atomic {
                    op: AtomicOp::Load,
                    ty: Ty::U64,
                    ptr: counters.clone(),
                    args: Vec::new(),
                },
            ),
            Stmt::Assign(
                Place::local(unregistered),
                Rvalue::BinOp(BinOp::Eq, Operand::Copy(Place::local(old)), int(0, Ty::U64)),
            ),
        ],
        spans: vec![entry_span, entry_span],
        term: Term::Switch {
            value: Operand::Copy(Place::local(unregistered)),
            cases: vec![(0, moved)],
            default: registering,
        },
        term_span: entry_span,
    };
    let entry = std::mem::replace(&mut body.blocks[0], check);
    body.blocks.push(entry);
    // what went back to the entry now goes to where it moved
    for block in &mut body.blocks[1..] {
        successors_mut(&mut block.term, |target| {
            if *target == 0 {
                *target = moved;
            }
        });
    }
    body.blocks.push(Block {
        stmts: Vec::new(),
        spans: Vec::new(),
        term: Term::Call {
            callee: Callee::Fn(register, Vec::new()),
            args: vec![
                counters,
                Operand::Const(Const::Str(symbol.to_string())),
                int(blocks as u64, Ty::USIZE),
            ],
            dest: Place::local(nothing),
            target: Some(moved),
        },
        term_span: entry_span,
    });
}

fn successors_mut(term: &mut Term, mut f: impl FnMut(&mut BlockIdx)) {
    match term {
        Term::Goto(b) => f(b),
        Term::Switch { cases, default, .. } => {
            for (_, b) in cases {
                f(b);
            }
            f(default);
        }
        Term::Call { target: Some(b), .. } | Term::Drop { target: b, .. } => f(b),
        Term::Call { target: None, .. } | Term::Return | Term::Unreachable => {}
    }
}

/// Take out each check of an index or a range: a switch on a comparison whose `0` case is a
/// block that calls one of `panics`. The switch goes straight on, the comparison goes, and
/// the block that panicked is left for nothing to reach.
fn remove_bounds_checks(body: &mut Cow<Body>, panics: &[ebe_sema::ty::DefId]) {
    let fails = |body: &Body, block: usize| {
        matches!(
            &body.blocks[block].term,
            Term::Call { callee: Callee::Fn(def, targs), .. } if targs.is_empty() && panics.contains(def)
        )
    };
    let checks: Vec<usize> = (0..body.blocks.len())
        .filter(|&i| match &body.blocks[i].term {
            Term::Switch { cases, .. } => {
                cases.len() == 1 && cases[0].0 == 0 && fails(body, cases[0].1 as usize)
            }
            _ => false,
        })
        .collect();
    if checks.is_empty() {
        return;
    }
    let body = body.to_mut();
    for i in checks {
        let block = &mut body.blocks[i];
        let Term::Switch { value, default, .. } = &block.term else { continue };
        let default = *default;
        // the comparison, when it is what the block does last and is made for the switch only
        if let Operand::Copy(Place { local, proj }) = value
            && proj.is_empty()
            && let Some(Stmt::Assign(
                Place { local: assigned, proj: assigned_proj },
                Rvalue::BinOp(..),
            )) = block.stmts.last()
            && assigned == local
            && assigned_proj.is_empty()
        {
            block.stmts.pop();
            block.spans.pop();
        }
        block.term = Term::Goto(default);
    }
}

fn const_switch_value(
    c: &Const,
    debug_assertions: Option<bool>,
    development: Option<bool>,
) -> Option<i128> {
    match c {
        Const::Bool(b) => Some(*b as i128),
        Const::Int(n, _) => Some(*n),
        Const::Char(ch) => Some(*ch as i128),
        Const::DebugAssertions => debug_assertions.map(|b| b as i128),
        Const::DevelopmentBuild => development.map(|b| b as i128),
        _ => None,
    }
}

fn block_switch_const(
    block: &Block,
    debug_assertions: Option<bool>,
    development: Option<bool>,
) -> Option<i128> {
    let Term::Switch { value, .. } = &block.term else { return None };
    match value {
        Operand::Const(c) => const_switch_value(c, debug_assertions, development),
        Operand::Copy(Place { local, proj }) | Operand::Move(Place { local, proj })
            if proj.is_empty() =>
        {
            // Walk statements backwards to find the last assignment to `local` in this block.
            for stmt in block.stmts.iter().rev() {
                if let Stmt::Assign(Place { local: dst, proj: dproj }, rv) = stmt
                    && dst == local
                    && dproj.is_empty()
                {
                    if let Rvalue::Use(Operand::Const(c)) = rv {
                        return const_switch_value(c, debug_assertions, development);
                    }
                    return None;
                }
            }
            None
        }
        _ => None,
    }
}

fn has_foldable_const_branch(
    body: &Body,
    debug_assertions: Option<bool>,
    development: Option<bool>,
) -> bool {
    body.blocks.iter().any(|b| block_switch_const(b, debug_assertions, development).is_some())
}

/// Fold `Term::Switch` on compile-time constant booleans/integers (such as `is_copy::<T>()`,
/// `needs_drop::<T>()`, `debug_assertions()`, `development_build()`) into `Term::Goto`, and
/// clear any blocks that become unreachable so dead branches are not monomorphized or emitted.
pub fn fold_const_branches(
    body: &mut Body,
    debug_assertions: Option<bool>,
    development: Option<bool>,
) {
    let mut changed = false;
    for block in &mut body.blocks {
        let Some(val) = block_switch_const(block, debug_assertions, development) else {
            continue;
        };
        let Term::Switch { cases, default, .. } = &block.term else { continue };
        let target = cases.iter().find(|(v, _)| *v == val as u64).map_or(*default, |(_, b)| *b);
        block.term = Term::Goto(target);
        changed = true;
    }
    if !changed || body.blocks.is_empty() {
        return;
    }
    let mut reachable = vec![false; body.blocks.len()];
    let mut stack = vec![0usize];
    reachable[0] = true;
    while let Some(idx) = stack.pop() {
        let mut visit = |b: BlockIdx| {
            let b = b as usize;
            if b < reachable.len() && !reachable[b] {
                reachable[b] = true;
                stack.push(b);
            }
        };
        match &body.blocks[idx].term {
            Term::Goto(b) => visit(*b),
            Term::Switch { cases, default, .. } => {
                for (_, b) in cases {
                    visit(*b);
                }
                visit(*default);
            }
            Term::Call { target: Some(b), .. } | Term::Drop { target: b, .. } => visit(*b),
            Term::Call { target: None, .. } | Term::Return | Term::Unreachable => {}
        }
    }
    for (idx, block) in body.blocks.iter_mut().enumerate() {
        if !reachable[idx] {
            block.stmts.clear();
            block.spans.clear();
            block.term = Term::Unreachable;
        }
    }
}
