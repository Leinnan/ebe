//! Inlining of small functions on monomorphic MIR, for a code generator that does not
//! inline: the body of a called function takes the place of the call.
//!
//! The call `d = f(a, b) -> next` becomes assignments of `a` and `b` to copies of `f`'s
//! parameters, `f`'s blocks with their locals and jumps renumbered, and, where `f`
//! returned, `d = <f's return local>` followed by `next`. The copied code takes the
//! position of the call: a panic or a backtrace inside it names the caller and that line.

use crate::mir::*;
use crate::mono::Instance;
use crate::passes::{FnConfig, Instrument, OptLevel};
use ebe_sema::item_tree::Inline;
use ebe_sema::scope::Env;
use std::borrow::Cow;
use std::collections::HashMap;

/// The most statements a function of several blocks can have to be copied into its callers:
/// accessors, operators, `Vec::push` and the like.
pub const INLINE_STATEMENTS: usize = 48;

/// A straight-line function, such as a matrix product, can have this many.
pub const INLINE_LEAF_STATEMENTS: usize = 96;

/// A wrapper this small, of one or two blocks, does not use up one of the [INLINE_DEPTH]
/// levels, so that chains like `normalize -> length -> dot` are copied all the way through.
pub const INLINE_WRAPPER_STATEMENTS: usize = 16;

/// How many levels of calls are copied: a copy of `push` brings `reserve` with it.
pub const INLINE_DEPTH: usize = 3;

/// The most levels of calls, wrappers included.
pub const INLINE_MAX_HOPS: usize = 8;

/// The largest function copied to a call that is not in a loop: the code around a call
/// that runs once gains nothing from a copy that costs as much to compile as any other.
pub const INLINE_COLD_STATEMENTS: usize = 12;

/// The most statements and terminators that copies add to one function.
const GROWTH: usize = 800;

fn size(body: &Body) -> usize {
    body.blocks.iter().map(|b| b.stmts.len() + 1).sum()
}

/// Whether `body` is a wrapper, which does not count towards [INLINE_DEPTH].
pub fn is_wrapper(body: &Body) -> bool {
    body.blocks.len() <= 2 && size(body) <= INLINE_WRAPPER_STATEMENTS
}

/// Whether `body` is small enough, and allowed, to be copied into a caller.
pub fn is_inlinable(body: &Body, env: &Env) -> bool {
    if let Some(sig) = env.fn_sig(body.def)
        && (sig.cold || sig.inline == Some(Inline::Never))
    {
        return false;
    }
    let statements = size(body);
    if body.blocks.len() == 1 {
        statements <= INLINE_LEAF_STATEMENTS
    } else {
        body.blocks.len() <= 16 && statements <= INLINE_STATEMENTS
    }
}

/// Whether a copy of `body` means what a call of it does. A function that reads its own
/// frame pointer, as the stack capture of the allocator does, has to stay a function, and
/// so does one that C calls.
fn can_be_copied(body: &Body) -> bool {
    !body.c_abi
        && !body.blocks.is_empty()
        && !body
            .blocks
            .iter()
            .flat_map(|b| &b.stmts)
            .any(|s| matches!(s, Stmt::Assign(_, Rvalue::FrameAddress)))
}

/// The functions that calls can be replaced with, by symbol: each as its own configuration
/// prepares it.
#[derive(Default)]
pub struct Callees<'a> {
    by_symbol: HashMap<&'a str, (&'a Body, FnConfig)>,
}

impl<'a> Callees<'a> {
    pub fn add(&mut self, symbol: &'a str, body: &'a Body, config: FnConfig, env: &Env) {
        // unoptimised code stays a function of its own, to be followed in a debugger
        let wanted = config.opt != OptLevel::None && config.instrument == Instrument::None;
        if wanted && is_inlinable(body, env) && can_be_copied(body) {
            self.by_symbol.insert(symbol, (body, config));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.by_symbol.is_empty()
    }
}

/// What a copied block came through: the functions copied to make it, outermost first.
#[derive(Clone, Default)]
struct Chain {
    symbols: Vec<String>,
    depth: usize,
    /// The call that ends the block is made over and over.
    in_loop: bool,
}

/// For each block of `body`, whether it can be reached from itself: Tarjan's algorithm for
/// strongly connected components, with a stack of its own for bodies of any size.
fn blocks_in_loops(body: &Body) -> Vec<bool> {
    const UNSEEN: u32 = u32::MAX;
    let n = body.blocks.len();
    let successors: Vec<Vec<usize>> = body
        .blocks
        .iter()
        .map(|b| {
            let mut next = Vec::new();
            b.term.for_each_successor(|to| next.push(to as usize));
            next
        })
        .collect();
    let mut order = vec![UNSEEN; n];
    let mut low = vec![0; n];
    let mut open = Vec::new();
    let mut is_open = vec![false; n];
    let mut in_loop = vec![false; n];
    let mut count = 0;
    for root in 0..n {
        if order[root] != UNSEEN {
            continue;
        }
        let mut path = vec![(root, 0)];
        while let Some(&(block, edge)) = path.last() {
            if edge == 0 {
                order[block] = count;
                low[block] = count;
                count += 1;
                open.push(block);
                is_open[block] = true;
            }
            if let Some(&next) = successors[block].get(edge) {
                path.last_mut().expect("the block being walked").1 += 1;
                if order[next] == UNSEEN {
                    path.push((next, 0));
                } else if is_open[next] {
                    low[block] = low[block].min(order[next]);
                }
                continue;
            }
            path.pop();
            if let Some(&(parent, _)) = path.last() {
                low[parent] = low[parent].min(low[block]);
            }
            if low[block] == order[block] {
                let start = open.iter().rposition(|&b| b == block).expect("the block is open");
                let cycle = open.len() - start > 1 || successors[block].contains(&block);
                for b in open.drain(start..) {
                    is_open[b] = false;
                    in_loop[b] = cycle;
                }
            }
        }
    }
    in_loop
}

/// `body`, the function `symbol` built as `config` says, with its calls of small functions
/// replaced by their code. A function that is not optimised, or that records what it runs,
/// is left as it is, and so is the program's entry point: nothing in it is hot, and a
/// backtrace ends at the frame of the `main` it calls.
pub fn inline_calls<'a>(
    body: &'a Body,
    symbol: &str,
    config: &FnConfig,
    callees: &Callees,
    env: &Env,
) -> Cow<'a, Body> {
    let entry = symbol == Instance::Main.symbol(env);
    if config.opt == OptLevel::None
        || config.instrument != Instrument::None
        || entry
        || callees.is_empty()
    {
        return Cow::Borrowed(body);
    }
    let mut out = Cow::Borrowed(body);
    let mut added = 0;
    let mut chains: Vec<Chain> = blocks_in_loops(body)
        .into_iter()
        .map(|in_loop| Chain { in_loop, ..Chain::default() })
        .collect();
    let mut at = 0;
    while at < out.blocks.len() {
        let found = match &out.blocks[at].term {
            Term::Call { callee, args, target: Some(_), .. } => {
                let called = match callee {
                    Callee::Fn(id, targs) => Some(Instance::Fn(*id, targs.clone()).symbol(env)),
                    Callee::Glue(glue, ty) => Some(Instance::Glue(*glue, ty.clone()).symbol(env)),
                    _ => None,
                };
                called.and_then(|called| {
                    let chain = &chains[at];
                    let &(inner, inner_config) = callees.by_symbol.get(called.as_str())?;
                    let fits = chain.depth < INLINE_DEPTH
                        && chain.symbols.len() < INLINE_MAX_HOPS
                        && called != symbol
                        && !chain.symbols.contains(&called)
                        && inner.arg_count as usize == args.len()
                        && (chain.in_loop || size(inner) <= INLINE_COLD_STATEMENTS)
                        && added + size(inner) <= GROWTH;
                    fits.then_some((called, inner, inner_config))
                })
            }
            _ => None,
        };
        if let Some((called, inner, inner_config)) = found {
            let mut chain = chains[at].clone();
            // a call in a loop of the copy is in a loop wherever the copy is
            let loops = blocks_in_loops(inner);
            chain.symbols.push(called);
            if !is_wrapper(inner) {
                chain.depth += 1;
            }
            added += size(inner);
            splice(out.to_mut(), at, inner, &inner_config);
            chains.extend(
                loops
                    .into_iter()
                    .map(|own| Chain { in_loop: own || chain.in_loop, ..chain.clone() }),
            );
            // the block the copy returns to is the caller's own
            chains.push(chains[at].clone());
        }
        at += 1;
    }
    out
}

/// Replace the call that ends block `at` with a copy of `inner`.
fn splice(body: &mut Body, at: usize, inner: &Body, config: &FnConfig) {
    let span = body.blocks[at].term_span;
    let entry = body.blocks.len() as BlockIdx;
    let after = entry + inner.blocks.len() as BlockIdx;
    let term = std::mem::replace(&mut body.blocks[at].term, Term::Goto(entry));
    let Term::Call { args, dest, target: Some(target), .. } = term else {
        unreachable!("splice is given a call that returns")
    };

    let base = body.locals.len() as LocalIdx;
    body.locals.extend(inner.locals.iter().map(|l| LocalDecl {
        ty: l.ty.clone(),
        name: None,
        span,
    }));
    body.const_asserts |= inner.const_asserts;
    body.refs_may_leave |= inner.refs_may_leave;

    // a copy and not a move: what a development build does to a moved value is for the
    // statements that the program wrote
    for (i, arg) in args.into_iter().enumerate() {
        let arg = match arg {
            Operand::Move(place) => Operand::Copy(place),
            other => other,
        };
        let param = Place::local(base + 1 + i as LocalIdx);
        body.blocks[at].stmts.push(Stmt::Assign(param, Rvalue::Use(arg)));
        body.blocks[at].spans.push(span);
    }

    for block in &inner.blocks {
        let mut copy = Block {
            stmts: block.stmts.clone(),
            spans: vec![span; block.stmts.len()],
            term: block.term.clone(),
            term_span: span,
        };
        for stmt in &mut copy.stmts {
            shift_stmt(stmt, base, config);
        }
        shift_term(&mut copy.term, base, entry, after, config);
        body.blocks.push(copy);
    }

    body.blocks.push(Block {
        stmts: vec![Stmt::Assign(dest, Rvalue::Use(Operand::Copy(Place::local(base + RETURN))))],
        spans: vec![span],
        term: Term::Goto(target),
        term_span: span,
    });
}

fn shift_place(place: &mut Place, base: LocalIdx) {
    place.local += base;
    for proj in &mut place.proj {
        if let Proj::Index(local) = proj {
            *local += base;
        }
    }
}

fn shift_operand(operand: &mut Operand, base: LocalIdx, config: &FnConfig) {
    match operand {
        Operand::Copy(place) | Operand::Move(place) => shift_place(place, base),
        // what these say is the copied function's configuration, not the caller's
        Operand::Const(Const::DebugAssertions) => {
            *operand = Operand::Const(Const::Bool(config.debug_assertions))
        }
        Operand::Const(Const::DevelopmentBuild) => {
            *operand = Operand::Const(Const::Bool(config.development))
        }
        Operand::Const(_) => {}
    }
}

fn shift_stmt(stmt: &mut Stmt, base: LocalIdx, config: &FnConfig) {
    match stmt {
        Stmt::Forget(local) | Stmt::StorageDead(local) => *local += base,
        Stmt::Assign(dest, rvalue) => {
            shift_place(dest, base);
            if let Some(place) = rvalue.place_mut() {
                shift_place(place, base);
            }
            rvalue.for_each_operand_mut(&mut |o| shift_operand(o, base, config));
        }
    }
}

/// Renumber a terminator of a copied block: its blocks start at `entry`, and a return goes
/// to `after`.
fn shift_term(
    term: &mut Term,
    base: LocalIdx,
    entry: BlockIdx,
    after: BlockIdx,
    config: &FnConfig,
) {
    match term {
        Term::Goto(block) => *block += entry,
        Term::Switch { value, cases, default } => {
            shift_operand(value, base, config);
            for (_, block) in cases {
                *block += entry;
            }
            *default += entry;
        }
        Term::Return => *term = Term::Goto(after),
        Term::Unreachable => {}
        Term::Call { callee, args, dest, target } => {
            match callee {
                Callee::Ptr(o) | Callee::Value(o) => shift_operand(o, base, config),
                Callee::ConstAssert(block) => *block += entry,
                Callee::Fn(..) | Callee::Glue(..) | Callee::Order(..) | Callee::TraitFn(..) => {}
            }
            args.iter_mut().for_each(|a| shift_operand(a, base, config));
            shift_place(dest, base);
            if let Some(block) = target {
                *block += entry;
            }
        }
        Term::Drop { place, target } => {
            shift_place(place, base);
            *target += entry;
        }
    }
}
