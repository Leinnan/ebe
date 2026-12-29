//! Lowering from typed HIR to MIR.
//!
//! Besides flattening expressions into a control-flow graph this pass decides where values
//! are moved, schedules destructor calls and `defer` bodies at every scope exit, and inserts
//! bounds checks. Scheduled drops are unconditional here; `analysis` later removes or guards
//! the ones for values that have been moved.

use std::collections::HashMap;

use ebe_sema::hir::{
    self, Align, Arm, BinOp, Builtin, ExprId, ExprKind, FormatKind, FormatSpec, IntOp, PatId,
    PatKind, UnOp,
};
use ebe_sema::scope::Env;
use ebe_sema::ty::{DefId, Diagnostic, IntTy, Lit, Span, Ty};

use crate::mir::*;

/// Functions and types of the core library the compiler emits calls to.
#[derive(Debug, Clone)]
pub struct LangItems {
    pub string: DefId,
    pub string_new: DefId,
    pub string_push_str: DefId,
    pub string_as_str: DefId,
    pub print_str: DefId,
    pub eprint_str: DefId,
    pub panic_str: DefId,
    pub panic_bounds: DefId,
    pub panic_div_zero: DefId,
    pub panic_range: DefId,
    pub check_str_range: DefId,
    pub fmt_pad: DefId,
    pub fmt_radix: DefId,
    pub fmt_float_fixed: DefId,
    pub fmt_float_exp: DefId,
    pub closure_env: DefId,
    pub closure_release: DefId,
    pub closure_take: DefId,
    pub box_take: DefId,
    pub static_get: DefId,
    pub thread_local_get: DefId,
    pub assert_failed: DefId,
}

/// The text a function was written in, for the locations runtime failures report.
pub struct Source {
    label: String,
    line_starts: Vec<u32>,
}

impl Source {
    /// `label` is how the file is named in messages, such as `src/main.ebe`.
    pub fn new(label: &str, text: &str) -> Source {
        let mut line_starts = vec![0];
        line_starts.extend(text.match_indices('\n').map(|(i, _)| i as u32 + 1));
        Source { label: label.to_string(), line_starts }
    }

    /// Construct from precomputed line start byte offsets (avoiding materialising a full-file string).
    pub fn from_line_starts(label: &str, line_starts: Vec<u32>) -> Source {
        Source { label: label.to_string(), line_starts }
    }

    /// Whether the file is one of the project's own.
    pub(crate) fn is_project(&self) -> bool {
        self.label.starts_with("src/")
    }

    /// The lines of the file that `span` covers, for the debug information of a body.
    fn lines(&self, span: Span) -> Lines {
        let first = self.line_starts.partition_point(|start| *start <= span.0).max(1) - 1;
        let starts: Vec<u32> = self.line_starts[first..]
            .iter()
            .copied()
            .take_while(|start| *start < span.1.max(span.0 + 1))
            .collect();
        Lines { file: self.label.clone(), first_line: first as u32 + 1, starts }
    }

    /// `file:line` of the start of `span`.
    fn location(&self, span: Span) -> String {
        let line = self.line_starts.partition_point(|start| *start <= span.0);
        format!("{}:{}", self.label, line.max(1))
    }
}

impl LangItems {
    pub fn find(env: &Env) -> Option<LangItems> {
        let string = env.core_type("String")?;
        Some(LangItems {
            string,
            string_new: env.method(string, "new")?,
            string_push_str: env.method(string, "push_str")?,
            string_as_str: env.as_str_method(string)?,
            print_str: env.core_fn("print_str")?,
            eprint_str: env.core_fn("eprint_str")?,
            panic_str: env.core_fn("panic_str")?,
            panic_bounds: env.core_fn("panic_bounds")?,
            panic_div_zero: env.core_fn("panic_div_zero")?,
            panic_range: env.core_fn("panic_range")?,
            check_str_range: env.core_fn("check_str_range")?,
            fmt_pad: env.core_fn("fmt_pad")?,
            fmt_radix: env.core_fn("fmt_radix")?,
            fmt_float_fixed: env.core_fn("fmt_float_fixed")?,
            fmt_float_exp: env.core_fn("fmt_float_exp")?,
            closure_env: env.core_fn("closure_env")?,
            closure_release: env.core_fn("closure_release")?,
            closure_take: env.core_fn("closure_take")?,
            box_take: env.core_fn("box_take")?,
            static_get: env.core_fn("static_get")?,
            thread_local_get: env.core_fn("thread_local_get")?,
            assert_failed: env.core_fn("assert_failed")?,
        })
    }
}

#[derive(Clone)]
enum ScopeEntry {
    Local(LocalIdx),
    /// A local of the source with nothing to drop.
    Storage(LocalIdx),
    Defer(ExprId),
}

struct LoopCtx {
    break_to: BlockIdx,
    continue_to: BlockIdx,
    depth: usize,
    /// Where the value a `break` leaves a `loop` with goes.
    dest: Option<Place>,
}

pub const DISCR_TY: Ty = Ty::Int(IntTy::U32);

struct Builder<'a> {
    /// The locals that hold the address of a constant's data: what is read through them is
    /// copied, never moved.
    const_data: std::collections::HashSet<LocalIdx>,
    /// The locals whose address a statement so far takes.
    borrowed: std::collections::HashSet<LocalIdx>,
    env: &'a Env,
    hir: &'a hir::Body,
    source: &'a Source,
    lang: Option<&'a LangItems>,
    locals: Vec<LocalDecl>,
    blocks: Vec<Block>,
    cur: BlockIdx,
    map: HashMap<hir::LocalId, LocalIdx>,
    /// In the body of a closure: where each captured variable lives, behind the pointer the
    /// closure's code receives.
    captured: HashMap<hir::LocalId, Place>,
    scopes: Vec<Vec<ScopeEntry>>,
    loops: Vec<LoopCtx>,
    diags: Vec<Diagnostic>,
    span: Span,
    /// In a `#[track_caller]` function: the hidden parameter that holds where it was called
    /// from.
    caller: Option<LocalIdx>,
    /// Where the source moves each local: the expression that names it. The move checker
    /// uses it to point at the operands of one statement that move the same local twice.
    moves: Vec<(LocalIdx, Span)>,
    /// The calls of `once` closures, which move what they call.
    used_up: Vec<Span>,
    /// The variables of a `let` without a value that are not `mut`: assigned once.
    once: Vec<LocalIdx>,
    /// Where the source assigns to one of them: the place in the body where the statements
    /// of the assignment begin, and the assignment's span.
    once_assigned: Vec<OnceAssign>,
    /// Whether the body calls `const_assert`, checked once it is concrete.
    const_asserts: bool,
}

/// How a relational operator reads the order of two values that are not numbers: a call
/// that compares references to them, and the statements after it.
pub(crate) struct OrderTest {
    pub callee: Callee,
    /// The local the call's result goes into.
    pub answer: LocalIdx,
    /// Set `dest`, a `bool`, from the answer.
    pub stmts: Vec<Stmt>,
}

/// `op` on two values of type `ty`, which have no order in some cases when `unordered`.
/// `local` makes a new local of the body.
pub(crate) fn order_test(
    op: BinOp,
    ty: &Ty,
    unordered: bool,
    ordering: DefId,
    dest: &Place,
    local: &mut dyn FnMut(Ty) -> LocalIdx,
) -> OrderTest {
    let mut stmts = Vec::new();
    // `Less`, `Equal` and `Greater` are the variants 0, 1 and 2, and 3 says that there is no
    // order
    let (callee, answer, which) = if unordered {
        let code = local(DISCR_TY);
        (Callee::Glue(Glue::PartialCmp, ty.clone()), code, code)
    } else {
        let order = local(Ty::Adt(ordering, Vec::new()));
        let which = local(DISCR_TY);
        stmts.push(Stmt::Assign(Place::local(which), Rvalue::Discriminant(Place::local(order))));
        (Callee::Glue(Glue::Cmp, ty.clone()), order, which)
    };
    let konst = |v: i128| Operand::Const(Const::Int(v, DISCR_TY));
    let mut tested = Operand::Copy(Place::local(which));
    let (test, against) = match (op, unordered) {
        (BinOp::Lt, _) => (BinOp::Eq, 0),
        (BinOp::Gt, _) => (BinOp::Eq, 2),
        (BinOp::Le, false) => (BinOp::Ne, 2),
        (BinOp::Le, true) => (BinOp::Lt, 2),
        (_, false) => (BinOp::Ne, 0),
        // `Equal` or `Greater`: 0 wraps around to the largest number
        (_, true) => {
            let shifted = local(DISCR_TY);
            stmts.push(Stmt::Assign(
                Place::local(shifted),
                Rvalue::wrapping(IntOp::WrappingSub, DISCR_TY, tested, konst(1)),
            ));
            tested = Operand::Copy(Place::local(shifted));
            (BinOp::Lt, 2)
        }
    };
    stmts.push(Stmt::Assign(dest.clone(), Rvalue::BinOp(test, tested, konst(against))));
    OrderTest { callee, answer, stmts }
}

pub fn lower_body(hir: &hir::Body, env: &Env, source: &Source) -> (Body, Vec<Diagnostic>) {
    let lang = LangItems::find(env);
    lower_body_with_lang(hir, env, source, lang.as_ref())
}

pub fn lower_body_with_lang(
    hir: &hir::Body,
    env: &Env,
    source: &Source,
    lang: Option<&LangItems>,
) -> (Body, Vec<Diagnostic>) {
    let (body, diags, ..) = lower_body_with_moves(hir, env, source, lang);
    (body, diags)
}

/// An assignment to a variable that can be assigned once (see
/// [crate::analysis::analyze_with_moves]).
pub(crate) struct OnceAssign {
    pub local: LocalIdx,
    pub block: BlockIdx,
    /// How many statements of the block come before the assignment's.
    pub stmt: usize,
    pub span: Span,
}

/// What [lower_body_with_moves] gives: the body, what was found wrong, where the source
/// moves each local, the assignments to locals that may be assigned once, and the calls of
/// `once` closures.
pub(crate) type LoweredWithMoves =
    (Body, Vec<Diagnostic>, Vec<(LocalIdx, Span)>, Vec<OnceAssign>, Vec<Span>);

/// As [lower_body_with_lang], and also where the source moves each local (see
/// [crate::analysis::analyze_with_moves]).
pub(crate) fn lower_body_with_moves(
    hir: &hir::Body,
    env: &Env,
    source: &Source,
    lang: Option<&LangItems>,
) -> LoweredWithMoves {
    let mut b = Builder {
        const_data: std::collections::HashSet::new(),
        borrowed: std::collections::HashSet::new(),
        env,
        hir,
        source,
        lang,
        locals: Vec::new(),
        blocks: Vec::new(),
        cur: 0,
        map: HashMap::new(),
        captured: HashMap::new(),
        scopes: vec![Vec::new()],
        loops: Vec::new(),
        diags: Vec::new(),
        span: hir.span,
        caller: None,
        moves: Vec::new(),
        used_up: Vec::new(),
        once: Vec::new(),
        once_assigned: Vec::new(),
        const_asserts: false,
    };
    b.locals.push(LocalDecl { ty: hir.ret_ty.clone(), name: None, span: hir.span });
    for &param in &hir.params {
        let local = hir.local(param);
        b.locals.push(LocalDecl {
            ty: local.ty.clone(),
            name: Some(local.name.clone()),
            span: local.span,
        });
        let idx = b.locals.len() as LocalIdx - 1;
        b.map.insert(param, idx);
        b.register_named(idx);
    }
    // the place it was called from comes last, after the parameters that are written
    if hir.closure.is_none() && env.fn_sig(hir.def).is_some_and(|sig| sig.track_caller) {
        b.locals.push(LocalDecl { ty: Ty::Str, name: None, span: hir.span });
        b.caller = Some(b.locals.len() as LocalIdx - 1);
    }
    let entry = b.new_block();
    b.start(entry);
    if let Some(closure) = &hir.closure
        && let Some(env) = b.map.get(&closure.env).copied()
    {
        if closure.once {
            b.take_captures(env, &closure.captures);
        } else {
            let count = closure.captures.len();
            for (i, captured) in closure.captures.iter().enumerate() {
                let mut place = Place::local(env).with(Proj::Deref);
                for field in hir::capture_path(i, count) {
                    place = place.with(Proj::Field(field));
                }
                b.captured.insert(*captured, place);
            }
        }
    }
    b.expr_into(hir.root, &Place::local(RETURN));
    b.span = (hir.span.1.saturating_sub(1), hir.span.1);
    b.pop_scope();
    b.terminate(Term::Return);
    let refs_may_leave = ebe_sema::traits::may_borrow(env, &hir.ret_ty)
        || hir.params.iter().any(|&param| {
            matches!(&hir.local(param).ty, Ty::Ref(to, true) if ebe_sema::traits::may_borrow(env, to))
        });
    let body = Body {
        refs_may_leave,
        def: hir.def,
        name: hir.name.clone(),
        generics: hir.generics.clone(),
        locals: b.locals,
        arg_count: hir.params.len() as u32 + u32::from(b.caller.is_some()),
        blocks: b.blocks,
        span: hir.span,
        projections: hir.has_proj,
        lines: source.lines(hir.span),
        c_abi: false,
        const_asserts: b.const_asserts,
    };
    (body, b.diags, b.moves, b.once_assigned, b.used_up)
}

impl<'a> Builder<'a> {
    // --- basic plumbing ---------------------------------------------------------------------

    /// The start of the body of a `once` closure: the captured variables move out of the
    /// heap, which is freed, into locals that the body owns like any others. What it gives
    /// away is gone, and the rest is dropped when it ends.
    fn take_captures(&mut self, env: LocalIdx, captures: &[hir::LocalId]) {
        let Some(lang) = self.lang else { return };
        let Ty::Ptr(stored) = self.locals[env as usize].ty.clone() else { return };
        if captures.is_empty() {
            return;
        }
        // nothing here is written in the source, which is what the empty span says
        let span = std::mem::take(&mut self.span);
        let tuple = self.raw_local((*stored).clone());
        let callee = Callee::Fn(lang.closure_take, vec![*stored]);
        self.call(callee, vec![Operand::Copy(Place::local(env))], Place::local(tuple), false);
        // dropped after the parameters, the first captured variable first
        let params = std::mem::take(self.scopes.last_mut().expect("scope"));
        for (i, captured) in captures.iter().enumerate().rev() {
            let mut place = Place::local(tuple);
            for field in hir::capture_path(i, captures.len()) {
                place = place.with(Proj::Field(field));
            }
            let local = self.declare_local(*captured);
            self.assign(Place::local(local), Rvalue::Use(Operand::Copy(place)));
            self.register_named(local);
        }
        self.scopes.last_mut().expect("scope").extend(params);
        self.push(Stmt::Forget(tuple));
        self.span = span;
    }

    fn new_block(&mut self) -> BlockIdx {
        self.blocks.push(Block {
            stmts: Vec::new(),
            spans: Vec::new(),
            term: Term::Unreachable,
            term_span: self.span,
        });
        self.blocks.len() as BlockIdx - 1
    }

    fn start(&mut self, block: BlockIdx) {
        self.cur = block;
    }

    fn push(&mut self, stmt: Stmt) {
        if let Stmt::Assign(
            _,
            Rvalue::Ref(place) | Rvalue::DataPtr(Operand::Copy(place) | Operand::Move(place)),
        ) = &stmt
            && !matches!(place.proj.first(), Some(Proj::Deref))
        {
            self.borrowed.insert(place.local);
        }
        let span = self.span;
        let block = &mut self.blocks[self.cur as usize];
        block.stmts.push(stmt);
        block.spans.push(span);
    }

    fn assign(&mut self, place: Place, rvalue: Rvalue) {
        self.push(Stmt::Assign(place, rvalue));
    }

    fn terminate(&mut self, term: Term) {
        let span = self.span;
        let block = &mut self.blocks[self.cur as usize];
        block.term = term;
        block.term_span = span;
    }

    fn goto(&mut self, target: BlockIdx) {
        self.terminate(Term::Goto(target));
    }

    /// Continue lowering unreachable code into a fresh block.
    fn start_dead(&mut self) {
        let dead = self.new_block();
        self.start(dead);
    }

    fn raw_local(&mut self, ty: Ty) -> LocalIdx {
        self.locals.push(LocalDecl { ty, name: None, span: self.span });
        self.locals.len() as LocalIdx - 1
    }

    fn droppable(&self, ty: &Ty) -> bool {
        !matches!(ty, Ty::Never | Ty::Error) && !self.env.is_copy(ty)
    }

    fn register(&mut self, local: LocalIdx) {
        self.scopes.last_mut().expect("scope").push(ScopeEntry::Local(local));
    }

    /// Ends a local of the source with the current scope: its value is dropped, and its storage
    /// is dead.
    fn register_named(&mut self, local: LocalIdx) {
        if self.droppable(&self.locals[local as usize].ty) {
            self.register(local);
        } else {
            self.scopes.last_mut().expect("scope").push(ScopeEntry::Storage(local));
        }
    }

    /// Marks the storage of a local dead, if a reference to it can exist. Temporaries are left
    /// alone: `{ &1 }` hands out a reference to one.
    fn storage_dead(&mut self, local: LocalIdx) {
        if self.locals[local as usize].name.is_some() && self.borrowed.contains(&local) {
            self.push(Stmt::StorageDead(local));
        }
    }

    /// A temporary that is dropped at the end of the current scope unless moved out.
    fn temp(&mut self, ty: &Ty) -> LocalIdx {
        let local = self.raw_local(ty.clone());
        if self.droppable(ty) {
            self.register(local);
        }
        local
    }

    fn declare_local(&mut self, id: hir::LocalId) -> LocalIdx {
        let local = self.hir.local(id);
        self.locals.push(LocalDecl {
            ty: local.ty.clone(),
            name: Some(local.name.clone()),
            span: local.span,
        });
        let idx = self.locals.len() as LocalIdx - 1;
        self.map.insert(id, idx);
        idx
    }

    fn ety(&self, e: ExprId) -> Ty {
        self.hir.expr(e).ty.clone()
    }

    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diags.push(Diagnostic::error(span, message));
    }

    fn show(&self, ty: &Ty) -> String {
        self.env.display(ty, &self.hir.generics)
    }

    fn call(&mut self, callee: Callee, mut args: Vec<Operand>, dest: Place, diverges: bool) {
        if let Callee::Fn(id, _) = &callee
            && self.env.fn_sig(*id).is_some_and(|sig| sig.track_caller)
        {
            args.push(self.location());
        }
        if diverges {
            self.terminate(Term::Call { callee, args, dest, target: None });
            self.start_dead();
        } else {
            let next = self.new_block();
            self.terminate(Term::Call { callee, args, dest, target: Some(next) });
            self.start(next);
        }
    }

    fn emit_drop(&mut self, place: Place) {
        let next = self.new_block();
        self.terminate(Term::Drop { place, target: next });
        self.start(next);
    }

    // --- scopes -----------------------------------------------------------------------------

    fn pop_scope(&mut self) {
        let entries = self.scopes.pop().expect("scope");
        self.run_exit(&entries);
    }

    fn run_exit(&mut self, entries: &[ScopeEntry]) {
        for entry in entries.iter().rev() {
            match entry {
                ScopeEntry::Local(l) => {
                    self.emit_drop(Place::local(*l));
                    self.storage_dead(*l);
                }
                ScopeEntry::Storage(l) => self.storage_dead(*l),
                ScopeEntry::Defer(e) => {
                    let saved = self.span;
                    self.scopes.push(Vec::new());
                    let ty = self.ety(*e);
                    let t = self.temp(&ty);
                    self.expr_into(*e, &Place::local(t));
                    self.pop_scope();
                    self.span = saved;
                }
            }
        }
    }

    /// Run the exit actions of every scope at index `depth` and above without popping them
    /// (used by `return`, `break`, `continue` and `?`).
    fn exit_to(&mut self, depth: usize) {
        let snapshot: Vec<Vec<ScopeEntry>> = self.scopes[depth..].to_vec();
        for entries in snapshot.iter().rev() {
            self.run_exit(entries);
        }
    }

    // --- operands and places ----------------------------------------------------------------

    fn lit_const(&self, lit: &Lit, ty: &Ty) -> Const {
        match (lit, ty) {
            (Lit::Int(v), Ty::Float(_)) => Const::Float((*v as f64).to_bits(), ty.clone()),
            (Lit::Int(v), _) => Const::Int(*v, ty.clone()),
            (Lit::Float(bits), _) => Const::Float(*bits, ty.clone()),
            (Lit::Bool(b), _) => Const::Bool(*b),
            (Lit::Char(c), _) => Const::Char(*c),
            (Lit::Str(s), _) => Const::Str(s.clone()),
            (Lit::CStr(s), _) => Const::CStr(s.clone()),
            (Lit::Include { hash, len, text }, _) => {
                Const::Include { hash: *hash, len: *len, text: *text }
            }
            (Lit::Unit, _) => Const::Unit,
        }
    }

    /// Read a place as a value: copy it if the type is copy, otherwise move it.
    fn consume(&mut self, place: Place, ty: &Ty, span: Span) -> Operand {
        // a constant's data is copied: it owns nothing and cleans nothing up
        if !self.droppable(ty) || self.const_data.contains(&place.local) {
            return Operand::Copy(place);
        }
        if place.proj.is_empty() {
            self.moves.push((place.local, span));
            return Operand::Move(place);
        }
        let msg = if let Some((name, whole)) = self.captured_root(&place) {
            let what = match whole {
                true => format!("`{name}`"),
                false => format!("a value of type `{}` out of `{name}`", self.show(ty)),
            };
            format!("a closure cannot give away {what}: {}", self.why_kept())
        } else if place.proj.iter().any(|p| matches!(p, Proj::Deref | Proj::Index(_))) {
            format!(
                "cannot move a value of type `{}` out of borrowed content; \
                 use `.clone()` or take a reference with `&`",
                self.show(ty)
            )
        } else {
            format!(
                "cannot move a field of type `{}` out of its parent; \
                 destructure the value with a pattern, take a reference, or use `.clone()`",
                self.show(ty)
            )
        };
        self.error(span, msg);
        Operand::Copy(place)
    }

    /// Why the closure whose body this is keeps what it captured, and what to write instead.
    fn why_kept(&self) -> String {
        let other = "use `.clone()`, pass the value to the closure as an argument, or keep it in an `Option` \
                     and call `take()`";
        match self.hir.closure.as_ref().and_then(|c| c.asked.as_deref()) {
            Some(asked) => format!(
                "{asked}, so it may call the closure more than once; if it calls it at most once, declare \
                 it as a `once` closure; otherwise {other}"
            ),
            None => format!(
                "it owns what it captured and may be called more than once; if it is called at most once, \
                 give it a `once` type, as in `let f: once || = ..`; otherwise {other}"
            ),
        }
    }

    /// The captured variable that `place` is (`true`) or is a part of (`false`). There is none
    /// when the way from the variable to the place goes through a reference or an index: that
    /// move would fail outside a closure too.
    fn captured_root(&self, place: &Place) -> Option<(String, bool)> {
        self.captured.iter().find_map(|(local, root)| {
            let rest = place.proj.strip_prefix(root.proj.as_slice())?;
            let owned = !rest.iter().any(|p| matches!(p, Proj::Deref | Proj::Index(_)));
            (place.local == root.local && owned)
                .then(|| (self.hir.local(*local).name.clone(), rest.is_empty()))
        })
    }

    fn operand(&mut self, e: ExprId) -> Operand {
        let expr = self.hir.expr(e);
        let (ty, span) = (expr.ty.clone(), expr.span);
        self.span = span;
        match &expr.kind {
            ExprKind::Lit(l) => Operand::Const(self.lit_const(l, &ty)),
            ExprKind::FnRef(id, targs) => {
                if self.env.fn_sig(*id).is_some_and(|sig| sig.track_caller) {
                    self.error(
                        span,
                        "a `#[track_caller]` function cannot be used as a function pointer; \
                         call it from a closure instead",
                    );
                }
                Operand::Const(Const::Fn(*id, targs.clone()))
            }
            ExprKind::VariantCtor { adt, targs, variant } => {
                Operand::Const(Const::VariantCtor(*adt, targs.clone(), *variant))
            }
            kind if kind.is_place() => {
                let p = self.place(e);
                self.consume(p, &ty, span)
            }
            _ => {
                let t = self.temp(&ty);
                self.expr_into(e, &Place::local(t));
                if self.droppable(&ty) {
                    Operand::Move(Place::local(t))
                } else {
                    Operand::Copy(Place::local(t))
                }
            }
        }
    }

    /// Evaluate an operand into a fresh unregistered local (so later code can refer to it).
    fn operand_local(&mut self, e: ExprId) -> LocalIdx {
        let ty = self.ety(e);
        let op = self.operand(e);
        let l = self.raw_local(ty);
        self.assign(Place::local(l), Rvalue::Use(op));
        l
    }

    fn bounds_check(&mut self, index: LocalIdx, len: LocalIdx) {
        let cmp = self.raw_local(Ty::Bool);
        self.assign(
            Place::local(cmp),
            Rvalue::BinOp(
                BinOp::Lt,
                Operand::Copy(Place::local(index)),
                Operand::Copy(Place::local(len)),
            ),
        );
        let ok = self.new_block();
        let fail = self.new_block();
        self.terminate(Term::Switch {
            value: Operand::Copy(Place::local(cmp)),
            cases: vec![(0, fail)],
            default: ok,
        });
        self.start(fail);
        match self.lang {
            Some(lang) => {
                let never = self.raw_local(Ty::Never);
                let at = self.here();
                self.call(
                    Callee::Fn(lang.panic_bounds, Vec::new()),
                    vec![Operand::Copy(Place::local(index)), Operand::Copy(Place::local(len)), at],
                    Place::local(never),
                    true,
                );
            }
            None => self.terminate(Term::Unreachable),
        }
        self.start(ok);
    }

    /// The tuple of captured variables `fields` as [hir::captures_ty] lays it out, built from
    /// the innermost tuple of the rest outwards.
    fn nested_captures(&mut self, stored: &Ty, mut fields: Vec<Operand>) -> LocalIdx {
        let most = ebe_sema::scope::MAX_TUPLE;
        if fields.len() > most
            && let Ty::Adt(_, parts) = stored
            && let Some(rest_ty) = parts.last()
        {
            let rest = fields.split_off(most - 1);
            let inner = self.nested_captures(rest_ty, rest);
            fields.push(Operand::Move(Place::local(inner)));
        }
        self.temp_op(
            Rvalue::Aggregate { ty: stored.clone(), variant: None, fields },
            stored.clone(),
        )
    }

    /// Build a closure value: its code, and the variables it captures moved to the heap.
    fn make_closure(&mut self, index: u32, captures: &[hir::LocalId], ty: &Ty, dest: &Place) {
        let Some(lang) = self.lang else {
            self.error(self.span, "closures need the core library, which is not available");
            return;
        };
        let (params, ret) = match ty {
            Ty::Adt(_, sig) => match sig.first() {
                Some(Ty::FnPtr(params, ret)) => (params.clone(), (**ret).clone()),
                _ => (Vec::new(), Ty::Unit),
            },
            _ => (Vec::new(), Ty::Unit),
        };
        let byte_ptr = Ty::ptr(Ty::U8);
        let null = || Operand::Const(Const::Null(Ty::ptr(Ty::U8)));
        let copy = |l: LocalIdx| Operand::Copy(Place::local(l));
        // the captured variables, as a tuple on the heap
        let captured_tys: Vec<Ty> =
            captures.iter().map(|l| self.hir.local(*l).ty.clone()).collect();
        let env_ref = &self.env;
        let tuple = hir::captures_ty(&captured_tys, &|name| env_ref.core_type(name));
        let (env, release, stored) = match tuple {
            Some(stored) => {
                let mut fields = Vec::new();
                for (local, cty) in captures.iter().zip(&captured_tys) {
                    let place = match (self.captured.get(local), self.map.get(local)) {
                        (Some(place), _) => place.clone(),
                        (None, Some(idx)) => Place::local(*idx),
                        (None, None) => Place::local(self.declare_local(*local)),
                    };
                    if !self.droppable(cty) {
                        fields.push(Operand::Copy(place));
                    } else if place.proj.is_empty() {
                        fields.push(Operand::Move(place));
                    } else {
                        let name = self.hir.local(*local).name.clone();
                        self.error(
                            self.span,
                            format!(
                                "a closure inside a closure cannot take `{name}` with it: the outer \
                                 closure owns it and may be called more than once. Capture a reference \
                                 or a clone instead, or give the outer closure a `once` type"
                            ),
                        );
                        // the body is not compiled; keep going so nothing else is reported
                        fields.push(Operand::Copy(place));
                    }
                }
                let values = self.nested_captures(&stored, fields);
                let env = self.raw_local(byte_ptr.clone());
                self.call(
                    Callee::Fn(lang.closure_env, vec![stored.clone()]),
                    vec![Operand::Move(Place::local(values))],
                    Place::local(env),
                    false,
                );
                let release_fn = Const::Fn(lang.closure_release, vec![stored.clone()]);
                let release_ty = Ty::FnPtr(vec![byte_ptr.clone()], Box::new(Ty::Unit));
                let release = self.temp_op(
                    Rvalue::Cast(Operand::Const(release_fn), release_ty, byte_ptr.clone()),
                    byte_ptr.clone(),
                );
                (copy(env), copy(release), stored)
            }
            _ => (null(), null(), Ty::U8),
        };
        // the code takes a pointer to the captured variables first
        let mut code_params = vec![Ty::ptr(stored)];
        code_params.extend(params);
        let generics = self.hir.generics.len() as u32;
        // closures are numbered by the function they are written in, however deeply
        let owner = self.hir.closure.as_ref().map_or(self.hir.def, |c| c.owner);
        let code = Const::Closure {
            def: hir::closure_def(owner, index),
            targs: (0..generics).map(Ty::Param).collect(),
            params: code_params.clone(),
            ret: ret.clone(),
        };
        let code_ty = Ty::FnPtr(code_params, Box::new(ret));
        let code =
            self.temp_op(Rvalue::Cast(Operand::Const(code), code_ty, byte_ptr.clone()), byte_ptr);
        let mut fields = vec![copy(code), env, release];
        // the body of a `once` closure that was written as one frees what it captured
        if self.once_closure(ty) {
            fields.push(null());
        }
        self.assign(dest.clone(), Rvalue::Aggregate { ty: ty.clone(), variant: None, fields });
    }

    /// Whether `ty` is the type of a closure that can be called one time only.
    fn once_closure(&self, ty: &Ty) -> bool {
        self.env.closure_kind(ty).is_some_and(|kind| kind.is_once())
    }

    /// Where the `once` closure that is being called moves to: it is used up. A field of a
    /// local takes the whole local with it, and the other fields are returned, to be dropped
    /// when the call is over.
    fn take_callee(
        &mut self,
        place: Place,
        ty: &Ty,
        span: Span,
    ) -> (LocalIdx, Option<(LocalIdx, Vec<Place>)>) {
        let callee = self.raw_local(ty.clone());
        self.span = span;
        self.used_up.push(span);
        if let Some(others) = self.fields_beside(&place) {
            let whole = place.local;
            self.moves.push((whole, span));
            self.assign(Place::local(callee), Rvalue::Use(Operand::Copy(place)));
            return (callee, Some((whole, others)));
        }
        let through = place.proj.iter().any(|p| matches!(p, Proj::Deref | Proj::Index(_)));
        let value = if through && self.captured_root(&place).is_none() {
            self.error(
                span,
                "calling a `once` closure uses it up, which needs the closure itself and not a \
                 reference to it or an element of a collection; keep it in an `Option` and call \
                 `take()`, or remove it from the collection",
            );
            Operand::Copy(place)
        } else {
            self.consume(place, ty, span)
        };
        self.assign(Place::local(callee), Rvalue::Use(value));
        (callee, None)
    }

    /// The box, if `e` is `*boxed`: the checker writes that as the box's pointer followed.
    fn boxed_by(&self, e: ExprId) -> Option<ExprId> {
        let ExprKind::Deref(pointer) = self.hir.expr(e).kind else { return None };
        let ExprKind::Field { base, index: 0 } = self.hir.expr(pointer).kind else { return None };
        let is_box =
            matches!(self.ety(base), Ty::Adt(id, _) if self.env.core_type("Box") == Some(id));
        is_box.then_some(base)
    }

    /// As [Self::take_callee] for a closure in a `Box`, which `boxed` at `place` is: the box
    /// is used up and freed, and its closure is what is called.
    fn take_boxed_callee(
        &mut self,
        place: Place,
        boxed: ExprId,
        ty: &Ty,
        span: Span,
    ) -> (LocalIdx, Option<(LocalIdx, Vec<Place>)>) {
        let box_ty = self.ety(boxed);
        let (taken, apart) = self.take_callee(place, &box_ty, span);
        let callee = self.raw_local(ty.clone());
        if let Some(lang) = self.lang {
            let take = Callee::Fn(lang.box_take, vec![ty.clone()]);
            self.call(take, vec![Operand::Move(Place::local(taken))], Place::local(callee), false);
        }
        (callee, apart)
    }

    /// After the call of a `once` closure: do with its captured variables what is left to do.
    fn free_captures(&mut self, callee: LocalIdx, env: LocalIdx) {
        let byte_ptr = Ty::ptr(Ty::U8);
        let after = Place::local(callee).with(Proj::Field(3));
        let address = Rvalue::Cast(Operand::Copy(after.clone()), byte_ptr.clone(), Ty::USIZE);
        let address = self.temp_op(address, Ty::USIZE);
        let free = self.new_block();
        let done = self.new_block();
        let value = Operand::Copy(Place::local(address));
        self.terminate(Term::Switch { value, cases: vec![(0, done)], default: free });
        self.start(free);
        let code_ty = Ty::FnPtr(vec![byte_ptr.clone()], Box::new(Ty::Unit));
        let code =
            self.temp_op(Rvalue::Cast(Operand::Copy(after), byte_ptr, code_ty.clone()), code_ty);
        let unit = self.raw_local(Ty::Unit);
        let args = vec![Operand::Copy(Place::local(env))];
        self.call(Callee::Ptr(Operand::Copy(Place::local(code))), args, Place::local(unit), false);
        self.goto(done);
        self.start(done);
    }

    /// For a field of a local, or a field of a field, the other fields that need dropping,
    /// if the local can be taken apart: nothing is behind a reference and no struct on the
    /// way has a `drop` method.
    fn fields_beside(&self, place: &Place) -> Option<Vec<Place>> {
        if place.proj.is_empty() || self.const_data.contains(&place.local) {
            return None;
        }
        let mut ty = self.locals[place.local as usize].ty.clone();
        let mut at = Place::local(place.local);
        let mut rest = Vec::new();
        for proj in &place.proj {
            let (Proj::Field(taken), Ty::Adt(id, targs)) = (proj, &ty) else { return None };
            let def = self.env.adt(*id).filter(|def| def.drop_fn.is_none())?;
            let ebe_sema::scope::AdtKind::Struct(fields) = &def.kind else { return None };
            for (i, field) in fields.iter().enumerate() {
                if i as u32 != *taken && self.droppable(&field.ty.subst(targs)) {
                    rest.push(at.with(Proj::Field(i as u32)));
                }
            }
            let next = fields.get(*taken as usize)?.ty.subst(targs);
            ty = next;
            at = at.with(proj.clone());
        }
        Some(rest)
    }

    /// A fresh local holding `value`.
    fn temp_op(&mut self, value: Rvalue, ty: Ty) -> LocalIdx {
        let local = self.raw_local(ty);
        self.assign(Place::local(local), value);
        local
    }

    /// `value as int` for a plain enum: the number of the variant `value` holds.
    fn enum_number(&mut self, adt: DefId, value: ExprId, dest: &Place, to: &Ty, span: Span) {
        let numbers: Vec<i128> = self
            .env
            .adt(adt)
            .map_or(Vec::new(), |a| a.variants().iter().map(|v| v.value).collect());
        let place = self.place(value);
        self.span = span;
        let konst = |n: i128| Rvalue::Use(Operand::Const(Const::Int(n, to.clone())));
        if numbers.len() <= 1 {
            // no tag to read
            self.assign(dest.clone(), konst(numbers.first().copied().unwrap_or(0)));
            return;
        }
        let tag = self.raw_local(DISCR_TY);
        self.assign(Place::local(tag), Rvalue::Discriminant(place));
        if numbers.iter().enumerate().all(|(i, n)| *n == i as i128) {
            let tag = Operand::Copy(Place::local(tag));
            self.assign(dest.clone(), Rvalue::Cast(tag, DISCR_TY, to.clone()));
            return;
        }
        let done = self.new_block();
        let blocks: Vec<BlockIdx> = numbers.iter().map(|_| self.new_block()).collect();
        self.terminate(Term::Switch {
            value: Operand::Copy(Place::local(tag)),
            cases: blocks.iter().enumerate().skip(1).map(|(i, b)| (i as u64, *b)).collect(),
            default: blocks[0],
        });
        for (block, number) in blocks.iter().zip(&numbers) {
            self.start(*block);
            self.assign(dest.clone(), konst(*number));
            self.goto(done);
        }
        self.start(done);
    }

    /// The source location of the code being lowered, as a `str` operand.
    fn here(&self) -> Operand {
        Operand::Const(Const::Str(self.source.location(self.span)))
    }

    /// The location a panic reports: where the function was called from when it is
    /// `#[track_caller]`, otherwise the code being lowered.
    fn location(&self) -> Operand {
        match self.caller {
            Some(local) => Operand::Copy(Place::local(local)),
            None => self.here(),
        }
    }

    /// Integer `/` and `%`. A zero divisor panics with a message; `MIN / -1`, which has no
    /// representable result, wraps like the rest of integer arithmetic instead of trapping.
    fn int_div(&mut self, op: BinOp, lhs: Operand, rhs: LocalIdx, ty: &Ty, dest: Place) {
        let rhs_op = || Operand::Copy(Place::local(rhs));
        let is = |this: &mut Self, value: i128| -> LocalIdx {
            let flag = this.raw_local(Ty::Bool);
            let konst = Operand::Const(Const::Int(value, ty.clone()));
            this.assign(Place::local(flag), Rvalue::BinOp(BinOp::Eq, rhs_op(), konst));
            flag
        };
        let zero = is(self, 0);
        let ok = self.new_block();
        let fail = self.new_block();
        self.terminate(Term::Switch {
            value: Operand::Copy(Place::local(zero)),
            cases: vec![(0, ok)],
            default: fail,
        });
        self.start(fail);
        match self.lang {
            Some(lang) => {
                let never = self.raw_local(Ty::Never);
                let at = self.here();
                self.call(
                    Callee::Fn(lang.panic_div_zero, Vec::new()),
                    vec![at],
                    Place::local(never),
                    true,
                );
            }
            None => self.terminate(Term::Unreachable),
        }
        self.start(ok);
        if !matches!(ty, Ty::Int(i) if i.signed()) {
            self.assign(dest, Rvalue::BinOp(op, lhs, rhs_op()));
            return;
        }
        let minus_one = is(self, -1);
        let plain = self.new_block();
        let wrap = self.new_block();
        let done = self.new_block();
        self.terminate(Term::Switch {
            value: Operand::Copy(Place::local(minus_one)),
            cases: vec![(0, plain)],
            default: wrap,
        });
        self.start(wrap);
        let wrapped = match op {
            BinOp::Div => Rvalue::UnOp(UnOp::Neg, lhs.clone()),
            _ => Rvalue::Use(Operand::Const(Const::Int(0, ty.clone()))),
        };
        self.assign(dest.clone(), wrapped);
        self.goto(done);
        self.start(plain);
        self.assign(dest, Rvalue::BinOp(op, lhs, rhs_op()));
        self.goto(done);
        self.start(done);
    }

    fn place(&mut self, e: ExprId) -> Place {
        let expr = self.hir.expr(e);
        let (ty, span) = (expr.ty.clone(), expr.span);
        match &expr.kind {
            ExprKind::Local(l) => match (self.captured.get(l), self.map.get(l)) {
                (Some(place), _) => place.clone(),
                (None, Some(idx)) => Place::local(*idx),
                (None, None) => Place::local(self.declare_local(*l)),
            },
            ExprKind::Field { base, index } => self.place(*base).with(Proj::Field(*index)),
            ExprKind::Deref(inner) => self.place(*inner).with(Proj::Deref),
            ExprKind::ConstData(id) => {
                let address = self.raw_local(Ty::ptr(ty.clone()));
                self.span = span;
                self.assign(
                    Place::local(address),
                    Rvalue::Use(Operand::Const(Const::ConstData(*id))),
                );
                self.const_data.insert(address);
                Place::local(address).with(Proj::Deref)
            }
            ExprKind::ConstBlockRef(def) => {
                let targs: Vec<Ty> = (0..self.hir.generics.len() as u32).map(Ty::Param).collect();
                let address = self.raw_local(Ty::ptr(ty.clone()));
                self.span = span;
                self.assign(
                    Place::local(address),
                    Rvalue::Use(Operand::Const(Const::ConstBlock(*def, targs))),
                );
                self.const_data.insert(address);
                Place::local(address).with(Proj::Deref)
            }
            ExprKind::GenericConst(def, targs) => {
                let address = self.raw_local(Ty::ptr(ty.clone()));
                self.span = span;
                self.assign(
                    Place::local(address),
                    Rvalue::Use(Operand::Const(Const::ConstBlock(*def, targs.clone()))),
                );
                self.const_data.insert(address);
                Place::local(address).with(Proj::Deref)
            }
            ExprKind::Index { base, index } => {
                let base_ty = self.ety(*base);
                let p = self.place(*base);
                let i = self.operand_local(*index);
                self.span = span;
                let len = self.raw_local(Ty::USIZE);
                match base_ty {
                    Ty::Array(_, n) => self.assign(
                        Place::local(len),
                        Rvalue::Use(Operand::Const(Const::Int(n as i128, Ty::USIZE))),
                    ),
                    _ => self.assign(Place::local(len), Rvalue::Len(p.clone())),
                }
                self.bounds_check(i, len);
                p.with(Proj::Index(i))
            }
            _ => {
                let t = self.temp(&ty);
                self.expr_into(e, &Place::local(t));
                Place::local(t)
            }
        }
    }

    fn ref_of(&mut self, place: Place, ty: Ty, mutable: bool) -> Operand {
        let r = self.raw_local(Ty::reference(ty, mutable));
        self.assign(Place::local(r), Rvalue::Ref(place));
        Operand::Copy(Place::local(r))
    }

    fn unit(&mut self, dest: &Place) {
        self.assign(dest.clone(), Rvalue::Use(Operand::Const(Const::Unit)));
    }

    // --- expressions ------------------------------------------------------------------------

    fn expr_into(&mut self, e: ExprId, dest: &Place) {
        let expr = self.hir.expr(e);
        let (ty, span) = (expr.ty.clone(), expr.span);
        self.span = span;
        match &expr.kind {
            ExprKind::Error => {}
            ExprKind::Lit(_) | ExprKind::FnRef(..) | ExprKind::VariantCtor { .. } => {
                let op = self.operand(e);
                self.assign(dest.clone(), Rvalue::Use(op));
            }
            ExprKind::Local(_)
            | ExprKind::Field { .. }
            | ExprKind::Index { .. }
            | ExprKind::Deref(_)
            | ExprKind::ConstData(_)
            | ExprKind::ConstBlockRef(_)
            | ExprKind::GenericConst(..) => {
                let p = self.place(e);
                self.span = span;
                let op = self.consume(p, &ty, span);
                self.assign(dest.clone(), Rvalue::Use(op));
            }
            ExprKind::ConstBlock(inner) => {
                self.expr_into(*inner, dest);
            }
            ExprKind::Adt { variant, fields, .. } => {
                let ops: Vec<Operand> = fields.iter().map(|f| self.operand(*f)).collect();
                self.span = span;
                self.assign(dest.clone(), Rvalue::Aggregate { ty, variant: *variant, fields: ops });
            }
            ExprKind::AdtUpdate { adt, fields, base, .. } => {
                let (adt, fields, base) = (*adt, fields.clone(), *base);
                // the fields that are named are made first, then the value the rest come from
                let given: Vec<Option<Operand>> =
                    fields.iter().map(|f| f.map(|f| self.operand(f))).collect();
                let Some(def) = self.env.adt(adt) else { return };
                let targs = match &ty {
                    Ty::Adt(_, targs) => targs.clone(),
                    _ => Vec::new(),
                };
                let ftys: Vec<Ty> = def.fields(None).iter().map(|f| f.ty.subst(&targs)).collect();
                let (has_drop, name) = (def.drop_fn.is_some(), def.name.clone());
                let (bty, bspan, base_is_place) = {
                    let b = self.hir.expr(base);
                    (b.ty.clone(), b.span, b.kind.is_place())
                };
                let mut src = self.place(base);
                // Only fields that own something move; when every field taken is copy the
                // base is read in place and stays usable, as with a field access.
                let moving = !self.const_data.contains(&src.local)
                    && ftys.iter().zip(&given).any(|(t, g)| g.is_none() && self.droppable(t));
                if moving && has_drop {
                    self.error(
                        bspan,
                        format!(
                            "`..` cannot move fields out of `{name}` because it has a `drop` method; \
                             name every field or take the others from a clone"
                        ),
                    );
                } else if moving && base_is_place {
                    let op = self.consume(src, &bty, bspan);
                    let t = self.temp(&bty);
                    self.assign(Place::local(t), Rvalue::Use(op));
                    src = Place::local(t);
                }
                let ops: Vec<Operand> = given
                    .into_iter()
                    .enumerate()
                    .map(|(i, g)| {
                        g.unwrap_or_else(|| Operand::Copy(Self::field_place(&src, None, i as u32)))
                    })
                    .collect();
                self.span = span;
                self.assign(dest.clone(), Rvalue::Aggregate { ty, variant: None, fields: ops });
                if moving && !has_drop && src.proj.is_empty() {
                    // the fields that were named instead are what is left of the base
                    for (i, fty) in ftys.iter().enumerate() {
                        if fields[i].is_some() && self.droppable(fty) {
                            self.emit_drop(Self::field_place(&src, None, i as u32));
                        }
                    }
                    self.push(Stmt::Forget(src.local));
                }
            }
            ExprKind::Array(elems) => {
                let ops: Vec<Operand> = elems.iter().map(|f| self.operand(*f)).collect();
                self.span = span;
                self.assign(dest.clone(), Rvalue::Array(ops));
            }
            ExprKind::Repeat(value, n) => {
                let op = self.operand(*value);
                self.span = span;
                self.assign(dest.clone(), Rvalue::Repeat(op, *n));
            }
            ExprKind::Block { stmts, tail } => {
                self.scopes.push(Vec::new());
                for stmt in stmts {
                    self.stmt(stmt);
                }
                match tail {
                    Some(t) => self.expr_into(*t, dest),
                    None if ty == Ty::Unit => {
                        self.span = span;
                        self.unit(dest);
                    }
                    None => {}
                }
                self.span = (span.1.saturating_sub(1), span.1);
                self.pop_scope();
            }
            ExprKind::If { cond, then, els } => {
                let c = self.cond(*cond);
                let then_b = self.new_block();
                let else_b = self.new_block();
                let join = self.new_block();
                self.terminate(Term::Switch {
                    value: Operand::Copy(Place::local(c)),
                    cases: vec![(0, else_b)],
                    default: then_b,
                });
                self.start(then_b);
                self.expr_into(*then, dest);
                self.goto(join);
                self.start(else_b);
                match els {
                    Some(els) => self.expr_into(*els, dest),
                    None => self.unit(dest),
                }
                self.goto(join);
                self.start(join);
            }
            ExprKind::Match { scrutinee, arms } => self.lower_match(*scrutinee, arms, dest),
            ExprKind::While { cond, body } => {
                let head = self.new_block();
                let body_b = self.new_block();
                let exit = self.new_block();
                self.goto(head);
                self.start(head);
                let c = self.cond(*cond);
                self.terminate(Term::Switch {
                    value: Operand::Copy(Place::local(c)),
                    cases: vec![(0, exit)],
                    default: body_b,
                });
                self.start(body_b);
                self.loop_body(*body, exit, head);
                self.goto(head);
                self.start(exit);
                self.span = span;
                self.unit(dest);
            }
            ExprKind::Loop { body } => {
                let head = self.new_block();
                let exit = self.new_block();
                self.goto(head);
                self.start(head);
                let valued = !matches!(expr.ty, Ty::Unit | Ty::Never | Ty::Error);
                self.loop_body_into(*body, exit, head, valued.then(|| dest.clone()));
                self.goto(head);
                self.start(exit);
                self.span = span;
                // a loop left with values has its value from the `break`s
                if !valued {
                    self.unit(dest);
                }
            }
            ExprKind::ForRange { var, start, end, inclusive, body } => {
                let ity = self.ety(*start);
                let counter = self.raw_local(ity.clone());
                self.expr_into(*start, &Place::local(counter));
                let end_l = self.raw_local(ity.clone());
                self.expr_into(*end, &Place::local(end_l));
                let head = self.new_block();
                let body_b = self.new_block();
                let incr = self.new_block();
                let exit = self.new_block();
                self.span = span;
                self.goto(head);
                self.start(head);
                let cmp = self.raw_local(Ty::Bool);
                self.assign(
                    Place::local(cmp),
                    Rvalue::BinOp(
                        if *inclusive { BinOp::Le } else { BinOp::Lt },
                        Operand::Copy(Place::local(counter)),
                        Operand::Copy(Place::local(end_l)),
                    ),
                );
                self.terminate(Term::Switch {
                    value: Operand::Copy(Place::local(cmp)),
                    cases: vec![(0, exit)],
                    default: body_b,
                });
                self.start(body_b);
                let v = self.declare_local(*var);
                self.assign(Place::local(v), Rvalue::Use(Operand::Copy(Place::local(counter))));
                self.loop_body(*body, exit, incr);
                self.goto(incr);
                self.start(incr);
                self.span = span;
                if *inclusive {
                    // stop before stepping past the end: `0..=255u8` would wrap to 0 and
                    // never finish
                    let last = self.raw_local(Ty::Bool);
                    self.assign(
                        Place::local(last),
                        Rvalue::BinOp(
                            BinOp::Eq,
                            Operand::Copy(Place::local(counter)),
                            Operand::Copy(Place::local(end_l)),
                        ),
                    );
                    let step = self.new_block();
                    self.terminate(Term::Switch {
                        value: Operand::Copy(Place::local(last)),
                        cases: vec![(0, step)],
                        default: exit,
                    });
                    self.start(step);
                }
                self.assign(
                    Place::local(counter),
                    Rvalue::wrapping(
                        IntOp::WrappingAdd,
                        ity.clone(),
                        Operand::Copy(Place::local(counter)),
                        Operand::Const(Const::Int(1, ity)),
                    ),
                );
                self.goto(head);
                self.start(exit);
                self.unit(dest);
            }
            ExprKind::ForEach { var, slice, by_ref, body } => {
                let sty = self.ety(*slice);
                let s = self.raw_local(sty);
                self.expr_into(*slice, &Place::local(s));
                self.span = span;
                let len = self.raw_local(Ty::USIZE);
                self.assign(Place::local(len), Rvalue::Len(Place::local(s)));
                let idx = self.raw_local(Ty::USIZE);
                self.assign(
                    Place::local(idx),
                    Rvalue::Use(Operand::Const(Const::Int(0, Ty::USIZE))),
                );
                let head = self.new_block();
                let body_b = self.new_block();
                let incr = self.new_block();
                let exit = self.new_block();
                self.goto(head);
                self.start(head);
                let cmp = self.raw_local(Ty::Bool);
                self.assign(
                    Place::local(cmp),
                    Rvalue::BinOp(
                        BinOp::Lt,
                        Operand::Copy(Place::local(idx)),
                        Operand::Copy(Place::local(len)),
                    ),
                );
                self.terminate(Term::Switch {
                    value: Operand::Copy(Place::local(cmp)),
                    cases: vec![(0, exit)],
                    default: body_b,
                });
                self.start(body_b);
                let v = self.declare_local(*var);
                let elem = Place::local(s).with(Proj::Index(idx));
                match by_ref {
                    Some(_) => self.assign(Place::local(v), Rvalue::Ref(elem)),
                    None => self.assign(Place::local(v), Rvalue::Use(Operand::Copy(elem))),
                }
                self.loop_body(*body, exit, incr);
                self.goto(incr);
                self.start(incr);
                self.span = span;
                self.assign(
                    Place::local(idx),
                    Rvalue::wrapping(
                        IntOp::WrappingAdd,
                        Ty::USIZE,
                        Operand::Copy(Place::local(idx)),
                        Operand::Const(Const::Int(1, Ty::USIZE)),
                    ),
                );
                self.goto(head);
                self.start(exit);
                self.unit(dest);
            }
            ExprKind::Return(value) => {
                if let Some(v) = value {
                    self.expr_into(*v, &Place::local(RETURN));
                }
                self.span = span;
                self.exit_to(0);
                self.terminate(Term::Return);
                self.start_dead();
            }
            ExprKind::Break { depth, value } => {
                let Some(ctx) = self.loops.iter().rev().nth(*depth as usize) else { return };
                let (target, scopes, into) = (ctx.break_to, ctx.depth, ctx.dest.clone());
                // the value first, while what it is made of is still there
                if let Some(value) = value {
                    match &into {
                        Some(into) => self.expr_into(*value, into),
                        None => {
                            let t = self.temp(&self.ety(*value));
                            self.expr_into(*value, &Place::local(t));
                        }
                    }
                }
                self.span = span;
                self.exit_to(scopes);
                self.goto(target);
                self.start_dead();
            }
            ExprKind::Continue { depth } => {
                let Some(ctx) = self.loops.iter().rev().nth(*depth as usize) else { return };
                let (target, scopes) = (ctx.continue_to, ctx.depth);
                self.exit_to(scopes);
                self.goto(target);
                self.start_dead();
            }
            ExprKind::Unary(op, inner) => {
                let v = self.operand(*inner);
                self.span = span;
                self.assign(dest.clone(), Rvalue::UnOp(*op, v));
            }
            ExprKind::Binary(op, lhs, rhs) => self.binary(*op, *lhs, *rhs, dest, span),
            ExprKind::Logic { and, lhs, rhs } => {
                let l = self.operand(*lhs);
                self.span = span;
                self.assign(dest.clone(), Rvalue::Use(l));
                let rhs_b = self.new_block();
                let end = self.new_block();
                let (cases, default) =
                    if *and { (vec![(0, end)], rhs_b) } else { (vec![(0, rhs_b)], end) };
                self.terminate(Term::Switch { value: Operand::Copy(dest.clone()), cases, default });
                self.start(rhs_b);
                self.expr_into(*rhs, dest);
                self.goto(end);
                self.start(end);
            }
            ExprKind::Assign { place, value } => {
                let vty = self.ety(*value);
                let tmp = self.operand_local(*value);
                let p = self.place(*place);
                self.span = span;
                if p.proj.is_empty() && self.once.contains(&p.local) {
                    let at = self.blocks[self.cur as usize].stmts.len();
                    self.once_assigned.push(OnceAssign {
                        local: p.local,
                        block: self.cur,
                        stmt: at,
                        span,
                    });
                }
                if self.droppable(&vty) {
                    self.emit_drop(p.clone());
                    self.assign(p, Rvalue::Use(Operand::Move(Place::local(tmp))));
                } else {
                    self.assign(p, Rvalue::Use(Operand::Copy(Place::local(tmp))));
                }
                self.unit(dest);
            }
            ExprKind::AssignOp { place, value, call: Some(call), .. } => {
                // `a += b` on a type of its own: the method takes the old value and `b`
                // and gives the new value. The place is worked out once.
                let ExprKind::Call { callee, .. } = &self.hir.expr(*call).kind else { return };
                let callee = match callee {
                    hir::Callee::Fn(id, targs) => Callee::Fn(*id, targs.clone()),
                    hir::Callee::TraitFn(id, targs) => self.trait_callee(*id, targs),
                    _ => return,
                };
                let pty = self.ety(*place);
                let rhs = self.operand(*value);
                let p = self.place(*place);
                self.span = span;
                // The old value goes into the call and is the method's from then on: it is
                // not dropped here, and the result takes its place.
                let result = self.temp(&pty);
                self.call(callee, vec![Operand::Copy(p.clone()), rhs], Place::local(result), false);
                self.assign(p, Rvalue::Use(Operand::Move(Place::local(result))));
                self.unit(dest);
            }
            ExprKind::AssignOp { op, place, value, call: None } => {
                let vty = self.ety(*value);
                let tmp = self.operand_local(*value);
                let p = self.place(*place);
                self.span = span;
                if matches!(op, BinOp::Div | BinOp::Rem) && matches!(vty, Ty::Int(_)) {
                    self.int_div(*op, Operand::Copy(p.clone()), tmp, &vty, p);
                } else {
                    self.assign(
                        p.clone(),
                        Rvalue::BinOp(*op, Operand::Copy(p), Operand::Copy(Place::local(tmp))),
                    );
                }
                self.unit(dest);
            }
            ExprKind::Call { callee, args } => self.lower_call(callee, args, dest, &ty, span),
            ExprKind::Ref { expr: inner, .. } => {
                // `&*p` of a pointer to a `dyn` value is that pointer: both of its words
                if let ExprKind::Deref(pointer) = &self.hir.expr(*inner).kind
                    && self.ety(*pointer).is_fat_pointer()
                {
                    let v = self.operand(*pointer);
                    self.span = span;
                    self.assign(dest.clone(), Rvalue::Use(v));
                    return;
                }
                let p = self.place(*inner);
                self.span = span;
                self.assign(dest.clone(), Rvalue::Ref(p));
            }
            ExprKind::Closure { index, captures } => {
                self.span = span;
                self.make_closure(*index, captures, &ty, dest);
            }
            ExprKind::CallClosure { f, args } => {
                // the closure stays where it is: its code and captured variables are read
                // out of it and called
                // `(*boxed)()` of a `once` closure: the box itself is what is used up
                let fty = self.ety(*f);
                let boxed = self.once_closure(&fty).then(|| self.boxed_by(*f)).flatten();
                let closure = self.place(boxed.unwrap_or(*f));
                let (params, ret) = match self.ety(*f) {
                    Ty::Adt(_, sig) => match sig.into_iter().next() {
                        Some(Ty::FnPtr(params, ret)) => (params, *ret),
                        _ => (Vec::new(), Ty::Unit),
                    },
                    _ => (Vec::new(), Ty::Unit),
                };
                let byte_ptr = Ty::ptr(Ty::U8);
                let mut ops: Vec<Operand> = args.iter().map(|a| self.operand(*a)).collect();
                self.span = span;
                let used_up = self.once_closure(&fty).then(|| match boxed {
                    Some(inner) => self.take_boxed_callee(closure.clone(), inner, &fty, span),
                    None => self.take_callee(closure.clone(), &fty, span),
                });
                let closure = match &used_up {
                    Some((taken, _)) => Place::local(*taken),
                    None => closure,
                };
                let code = self.temp_op(
                    Rvalue::Use(Operand::Copy(closure.with(Proj::Field(0)))),
                    byte_ptr.clone(),
                );
                let env = self.temp_op(
                    Rvalue::Use(Operand::Copy(closure.with(Proj::Field(1)))),
                    byte_ptr.clone(),
                );
                let mut code_params = vec![byte_ptr.clone()];
                code_params.extend(params);
                let code_ty = Ty::FnPtr(code_params, Box::new(ret));
                let callee = self.temp_op(
                    Rvalue::Cast(Operand::Copy(Place::local(code)), byte_ptr, code_ty.clone()),
                    code_ty,
                );
                ops.insert(0, Operand::Copy(Place::local(env)));
                let diverges = ty == Ty::Never;
                self.call(
                    Callee::Ptr(Operand::Copy(Place::local(callee))),
                    ops,
                    dest.clone(),
                    diverges,
                );
                if let Some((taken, apart)) = used_up
                    && !diverges
                {
                    // the other fields outlive the call, which may refer to them
                    if let Some((whole, others)) = apart {
                        for field in others {
                            self.emit_drop(field);
                        }
                        self.push(Stmt::Forget(whole));
                    }
                    self.free_captures(taken, env);
                }
            }
            ExprKind::SubSlice { base, start, end, inclusive } => {
                let elem = match self.ety(*base) {
                    Ty::Slice(elem, _) => *elem,
                    _ => Ty::U8,
                };
                let whole = self.operand_local(*base);
                let konst = |n: i128| Rvalue::Use(Operand::Const(Const::Int(n, Ty::USIZE)));
                let low = match start {
                    Some(e) => self.operand_local(*e),
                    None => self.temp_op(konst(0), Ty::USIZE),
                };
                let stated_end = end.map(|e| self.operand_local(e));
                self.span = span;
                let len = self.temp_op(Rvalue::Len(Place::local(whole)), Ty::USIZE);
                let copy = |l: LocalIdx| Operand::Copy(Place::local(l));
                let high = match stated_end {
                    Some(e) if *inclusive => {
                        let one = Operand::Const(Const::Int(1, Ty::USIZE));
                        let sum = Rvalue::wrapping(IntOp::WrappingAdd, Ty::USIZE, copy(e), one);
                        self.temp_op(sum, Ty::USIZE)
                    }
                    Some(e) => e,
                    None => len,
                };
                // Check an inclusive end before relying on the incremented bound,
                // since adding one to usize::MAX wraps.
                let (end, end_cmp) = match (stated_end, *inclusive) {
                    (Some(end), true) => (end, BinOp::Lt),
                    _ => (high, BinOp::Le),
                };
                let fail = self.new_block();
                for (op, smaller, larger) in [(BinOp::Le, low, high), (end_cmp, end, len)] {
                    let ordered =
                        self.temp_op(Rvalue::BinOp(op, copy(smaller), copy(larger)), Ty::Bool);
                    let ok = self.new_block();
                    self.terminate(Term::Switch {
                        value: copy(ordered),
                        cases: vec![(0, fail)],
                        default: ok,
                    });
                    self.start(ok);
                }
                let resume = self.cur;
                self.start(fail);
                match self.lang {
                    Some(lang) => {
                        let never = self.raw_local(Ty::Never);
                        let at = self.here();
                        self.call(
                            Callee::Fn(lang.panic_range, Vec::new()),
                            vec![copy(low), copy(high), copy(len), at],
                            Place::local(never),
                            true,
                        );
                    }
                    None => self.terminate(Term::Unreachable),
                }
                self.start(resume);
                if ty == Ty::Str
                    && let Some(lang) = &self.lang
                {
                    let check = lang.check_str_range;
                    let unit = self.raw_local(Ty::Unit);
                    self.call(
                        Callee::Fn(check, Vec::new()),
                        vec![copy(whole), copy(low), copy(high), self.here()],
                        Place::local(unit),
                        false,
                    );
                }
                let ptr_ty = Ty::ptr(elem.clone());
                let data = self.temp_op(Rvalue::DataPtr(copy(whole)), ptr_ty.clone());
                let first = self.temp_op(
                    Rvalue::PtrOffset { ptr: copy(data), offset: copy(low), elem },
                    ptr_ty,
                );
                // wraps only where `bounds_checks` is off and the range is backwards
                let difference =
                    Rvalue::wrapping(IntOp::WrappingSub, Ty::USIZE, copy(high), copy(low));
                let count = self.temp_op(difference, Ty::USIZE);
                self.assign(dest.clone(), Rvalue::MakeSlice { ptr: copy(first), len: copy(count) });
            }
            ExprKind::Cast(inner) => {
                let from = self.ety(*inner);
                if let Ty::Adt(adt, _) = &from {
                    self.enum_number(*adt, *inner, dest, &ty, span);
                    return;
                }
                let v = self.operand(*inner);
                self.span = span;
                if from.is_fat_pointer() && ty.is_fat_pointer() {
                    // one kind of pointer to a `dyn` value as another: the same two words
                    self.assign(dest.clone(), Rvalue::Use(v));
                } else if from.is_fat_pointer() {
                    // of a pointer to a `dyn` value, the address of the value is what is left
                    self.assign(dest.clone(), Rvalue::DataPtr(v));
                } else {
                    self.assign(dest.clone(), Rvalue::Cast(v, from, ty));
                }
            }
            ExprKind::Static(id) => {
                // where the value is: the core library makes it on the first use
                let (Some(sig), Some(lang)) = (self.env.static_sig(*id), self.lang) else {
                    self.diags.push(Diagnostic::error(
                        span,
                        "internal error: a static without the core library",
                    ));
                    return;
                };
                if sig.const_promoted {
                    self.span = span;
                    self.assign(dest.clone(), Rvalue::Use(Operand::Const(Const::StaticData(*id))));
                    return;
                }
                let getter = if sig.thread_local { lang.thread_local_get } else { lang.static_get };
                self.span = span;
                self.call(
                    Callee::Fn(getter, vec![sig.ty.clone()]),
                    vec![
                        Operand::Const(Const::StaticBlock(*id)),
                        Operand::Const(Const::Fn(*id, Vec::new())),
                        Operand::Const(Const::Str(sig.name.clone())),
                    ],
                    dest.clone(),
                    false,
                );
            }
            ExprKind::Retag { expr: inner } => {
                let from = self.ety(*inner);
                let value = self.operand(*inner);
                self.span = span;
                if self.once_closure(&ty) && !self.once_closure(&from) {
                    // a `once` closure also holds what to do with the captured variables
                    // after its call: here, what dropping the closure does
                    let old = self.temp_op(Rvalue::Use(value), from);
                    let field = |i| Place::local(old).with(Proj::Field(i));
                    let fields = vec![
                        Operand::Copy(field(0)),
                        Operand::Copy(field(1)),
                        Operand::Copy(field(2)),
                        Operand::Move(field(2)),
                    ];
                    self.assign(
                        dest.clone(),
                        Rvalue::Aggregate { ty: ty.clone(), variant: None, fields },
                    );
                } else {
                    // the value moves into its new type as it is
                    self.assign(dest.clone(), Rvalue::Use(value));
                }
            }
            ExprKind::Unsize { expr: inner } => {
                let from = self.ety(*inner);
                let byte_ptr = Ty::ptr(Ty::U8);
                // the table of the type behind the pointer goes where a view has its length
                let widen = |this: &mut Self, pointer: Operand, concrete: &Ty, dynamic: &Ty| {
                    // a `dyn` value has its table already, which names that of the supertrait
                    if matches!(concrete, Ty::Dyn(_) | Ty::Param(_) | Ty::Proj(_)) {
                        return Rvalue::Unsize(pointer, concrete.clone(), dynamic.clone());
                    }
                    let address = Operand::Const(Const::Vtable(concrete.clone(), dynamic.clone()));
                    let table =
                        this.temp_op(Rvalue::Cast(address, byte_ptr.clone(), Ty::USIZE), Ty::USIZE);
                    Rvalue::MakeSlice { ptr: pointer, len: Operand::Copy(Place::local(table)) }
                };
                match (&from, &ty) {
                    (
                        Ty::Ref(source, _) | Ty::Ptr(source),
                        Ty::Ref(target, _) | Ty::Ptr(target),
                    ) => {
                        let pointer = self.operand(*inner);
                        self.span = span;
                        let wide = widen(self, pointer, source, target);
                        self.assign(dest.clone(), wide);
                    }
                    // a `Box`: the pointer it holds is widened, and the box as it was is no more
                    (Ty::Adt(_, source), Ty::Adt(_, target))
                        if source.len() == 1 && target.len() == 1 =>
                    {
                        let held = self.operand_local(*inner);
                        self.span = span;
                        // each step is a move, so that the analyses see the new box own
                        // what the old one did
                        let thin = Operand::Move(Place::local(held).with(Proj::Field(0)));
                        let thin = self.temp_op(Rvalue::Use(thin), Ty::ptr(source[0].clone()));
                        let thin = Operand::Move(Place::local(thin));
                        let wide = widen(self, thin, &source[0], &target[0]);
                        let wide = self.temp_op(wide, Ty::ptr(target[0].clone()));
                        self.assign(
                            dest.clone(),
                            Rvalue::Aggregate {
                                ty: ty.clone(),
                                variant: None,
                                fields: vec![Operand::Move(Place::local(wide))],
                            },
                        );
                    }
                    _ => self.error(
                        span,
                        "internal error: a `dyn` value made of something that is not a pointer",
                    ),
                }
            }
            ExprKind::Try { expr: inner, is_option, wrap } => {
                self.lower_try(*inner, *is_option, wrap, dest, span)
            }
            ExprKind::Format { kind, pieces, args, specs } => {
                self.lower_format(*kind, pieces, args, specs, dest, span)
            }
        }
    }

    /// Evaluate a condition in its own scope so temporaries die before branching.
    fn cond(&mut self, e: ExprId) -> LocalIdx {
        self.scopes.push(Vec::new());
        let op = self.operand(e);
        let c = self.raw_local(Ty::Bool);
        self.assign(Place::local(c), Rvalue::Use(op));
        self.pop_scope();
        c
    }

    fn loop_body(&mut self, body: ExprId, break_to: BlockIdx, continue_to: BlockIdx) {
        self.loop_body_into(body, break_to, continue_to, None);
    }

    fn loop_body_into(
        &mut self,
        body: ExprId,
        break_to: BlockIdx,
        continue_to: BlockIdx,
        dest: Option<Place>,
    ) {
        self.loops.push(LoopCtx { break_to, continue_to, depth: self.scopes.len(), dest });
        // each round has a scope of its own: what it made (the value `while let` looks at, say)
        // goes at the end of the round, and `break` and `continue` let it go too
        self.scopes.push(Vec::new());
        let ty = self.ety(body);
        let t = self.raw_local(ty);
        self.expr_into(body, &Place::local(t));
        self.pop_scope();
        self.loops.pop();
    }

    fn stmt(&mut self, stmt: &hir::Stmt) {
        match stmt {
            hir::Stmt::Let { pat, init } => {
                let p = self.hir.pat(*pat);
                let pty = p.ty.clone();
                self.span = p.span;
                // The temporaries the value is made with live to the end of the block, as
                // the value may point into them; when its type cannot, they go at the end of
                // the `let`, so that `let n = *m.lock();` lets go of the lock at once.
                let short = !ebe_sema::traits::may_borrow(self.env, &pty);
                match (&p.kind, init) {
                    (PatKind::Bind { local, by_ref: None }, _) => {
                        let l = self.declare_local(*local);
                        if init.is_none() && !self.hir.local(*local).mutable {
                            self.once.push(l);
                        }
                        if let Some(init) = init {
                            if short {
                                self.scopes.push(Vec::new());
                            }
                            self.expr_into(*init, &Place::local(l));
                            if short {
                                self.pop_scope();
                            }
                        }
                        self.register_named(l);
                    }
                    (_, Some(init)) => {
                        let ity = self.ety(*init);
                        let short = short && !ebe_sema::traits::may_borrow(self.env, &ity);
                        // the whole value lives with the bindings made from it
                        let t = self.temp(&ity);
                        if short {
                            self.scopes.push(Vec::new());
                        }
                        self.expr_into(*init, &Place::local(t));
                        if short {
                            self.pop_scope();
                        }
                        self.bind_pat(*pat, &Place::local(t));
                    }
                    (_, None) => {}
                }
            }
            hir::Stmt::Expr(e) => {
                self.scopes.push(Vec::new());
                let ty = self.ety(*e);
                let t = self.temp(&ty);
                self.expr_into(*e, &Place::local(t));
                self.pop_scope();
            }
            hir::Stmt::Defer(e) => {
                self.scopes.last_mut().expect("scope").push(ScopeEntry::Defer(*e));
            }
        }
    }

    fn in_core(&self) -> bool {
        let owner = ebe_sema::hir::closure_owner(self.hir.def).unwrap_or(self.hir.def);
        self.env.fn_sig(owner).is_some_and(|sig| ebe_sema::scope::is_core_package(&sig.package))
    }

    fn is_primitive(ty: &Ty) -> bool {
        matches!(
            ty,
            Ty::Int(_)
                | Ty::Float(_)
                | Ty::Bool
                | Ty::Char
                | Ty::Ptr(_)
                | Ty::FnPtr(..)
                | Ty::Never
                | Ty::Error
        )
    }

    /// References to the two sides of a comparison of values of type `ty`. A `String`
    /// compared with a `str` is viewed as one here, after both sides have run, so that the
    /// view cannot be left behind by a right side that grows the `String`.
    fn compared(&mut self, lhs: ExprId, rhs: ExprId, ty: &Ty) -> (Operand, Operand) {
        let mut sides = [lhs, rhs].map(|side| {
            let sty = self.ety(side);
            let place = self.place(side);
            (self.ref_of(place, sty.clone(), false), sty)
        });
        for (side, sty) in &mut sides {
            if *ty == Ty::Str
                && let Some(lang) = self.lang
                && matches!(sty, Ty::Adt(id, _) if *id == lang.string)
            {
                let view = self.raw_local(Ty::Str);
                self.call(
                    Callee::Fn(lang.string_as_str, Vec::new()),
                    vec![side.clone()],
                    Place::local(view),
                    false,
                );
                *side = self.ref_of(Place::local(view), Ty::Str, false);
            }
        }
        let [(a, _), (b, _)] = sides;
        (a, b)
    }

    fn binary(&mut self, op: BinOp, lhs: ExprId, rhs: ExprId, dest: &Place, span: Span) {
        let mut lty = self.ety(lhs);
        // the one comparison of two types is between a `String` and a `str`
        if op.is_comparison()
            && lty != Ty::Str
            && self.ety(rhs) == Ty::Str
            && matches!(lty, Ty::Adt(..))
        {
            lty = Ty::Str;
        }
        if matches!(op, BinOp::Div | BinOp::Rem) && matches!(lty, Ty::Int(_)) {
            let l = self.operand_local(lhs);
            let r = self.operand_local(rhs);
            self.span = span;
            self.int_div(op, Operand::Copy(Place::local(l)), r, &lty, dest.clone());
            return;
        }
        let ordering = matches!(op, BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge);
        if ordering && !Self::is_primitive(&lty) {
            // any other type orders structurally: compare, then test the sign of the result
            if lty == Ty::Unit {
                self.operand(lhs);
                self.operand(rhs);
                self.span = span;
                let holds = matches!(op, BinOp::Le | BinOp::Ge);
                self.assign(dest.clone(), Rvalue::Use(Operand::Const(Const::Bool(holds))));
                return;
            }
            let (ra, rb) = self.compared(lhs, rhs, &lty);
            self.span = span;
            let known = self.env.reveal(&lty).into_owned();
            // Code of `core` that is generic orders values to sort, search and pick them,
            // which takes a total order, so there the operators are `cmp`. Everywhere else a
            // NaN has no order, and a type that is not known yet may hold one.
            let unknown = known.has_param() || known.has_proj();
            let in_core = unknown && self.in_core();
            if unknown && !in_core {
                self.call(Callee::Order(op, lty), vec![ra, rb], dest.clone(), false);
                return;
            }
            let Some(ordering) = self.env.core_type("Ordering") else {
                self.error(span, "the core library has no `Ordering`");
                return;
            };
            let unordered = !in_core && crate::glue::may_be_unordered(&known, self.env);
            let test =
                order_test(op, &lty, unordered, ordering, dest, &mut |ty| self.raw_local(ty));
            self.call(test.callee, vec![ra, rb], Place::local(test.answer), false);
            for stmt in test.stmts {
                if let Stmt::Assign(place, value) = stmt {
                    self.assign(place, value);
                }
            }
            return;
        }
        if Self::is_primitive(&lty) || !matches!(op, BinOp::Eq | BinOp::Ne) {
            let l = self.operand_local(lhs);
            let r = self.operand(rhs);
            self.span = span;
            self.assign(dest.clone(), Rvalue::BinOp(op, Operand::Copy(Place::local(l)), r));
            return;
        }
        if lty == Ty::Unit {
            self.operand(lhs);
            self.operand(rhs);
            self.span = span;
            self.assign(dest.clone(), Rvalue::Use(Operand::Const(Const::Bool(op == BinOp::Eq))));
            return;
        }
        let (ra, rb) = self.compared(lhs, rhs, &lty);
        self.span = span;
        self.call(Callee::Glue(Glue::Eq, lty), vec![ra, rb], dest.clone(), false);
        if op == BinOp::Ne {
            self.assign(dest.clone(), Rvalue::UnOp(UnOp::Not, Operand::Copy(dest.clone())));
        }
    }

    /// A call of a method as its trait declares it. For a type that is known this is what
    /// the compiler derives for it, such as its `==`. For a type parameter it is settled in
    /// each instance.
    fn trait_callee(&self, id: DefId, targs: &[Ty]) -> Callee {
        let known = !targs.iter().any(|t| t.has_param() || t.has_proj());
        match known.then(|| crate::mono::trait_method(id, targs, self.env)) {
            Some(Ok(callee)) => callee,
            _ => Callee::TraitFn(id, targs.to_vec()),
        }
    }

    fn lower_call(
        &mut self,
        callee: &hir::Callee,
        args: &[ExprId],
        dest: &Place,
        ty: &Ty,
        span: Span,
    ) {
        let diverges = *ty == Ty::Never;
        match callee {
            hir::Callee::Fn(id, targs) => {
                let ops: Vec<Operand> = args.iter().map(|a| self.operand(*a)).collect();
                self.span = span;
                self.call(Callee::Fn(*id, targs.clone()), ops, dest.clone(), diverges);
            }
            hir::Callee::TraitFn(id, targs) => {
                let mut ops: Vec<Operand> = args.iter().map(|a| self.operand(*a)).collect();
                self.span = span;
                // a method of a `dyn` value: its code is found in the table the value carries
                if let Some(Ty::Dyn(d)) = targs.first()
                    && let (Some(slot), Some(fn_ty)) = (
                        crate::dynamic::slot(self.env, d, *id, targs),
                        crate::dynamic::method_ty(self.env, *id, targs),
                    )
                    && let Some(receiver) = ops.first().cloned()
                {
                    let mut emit = |ty: Ty, rv: Rvalue| self.temp_op(rv, ty);
                    if let Some((function, data)) =
                        crate::dynamic::callee(&receiver, slot, fn_ty, &mut emit)
                    {
                        ops[0] = data;
                        self.call(Callee::Ptr(function), ops, dest.clone(), diverges);
                        return;
                    }
                }
                let callee = self.trait_callee(*id, targs);
                self.call(callee, ops, dest.clone(), diverges);
            }
            hir::Callee::Ptr(f) => {
                let fl = self.operand_local(*f);
                let ops: Vec<Operand> = args.iter().map(|a| self.operand(*a)).collect();
                self.span = span;
                self.call(
                    Callee::Value(Operand::Copy(Place::local(fl))),
                    ops,
                    dest.clone(),
                    diverges,
                );
            }
            hir::Callee::Builtin(builtin, targs) => {
                let targ = targs.first().cloned().unwrap_or(Ty::Error);
                self.builtin(*builtin, targ, args, dest, span);
            }
        }
    }

    fn builtin(&mut self, builtin: Builtin, targ: Ty, args: &[ExprId], dest: &Place, span: Span) {
        let konst = |c: Const| Rvalue::Use(Operand::Const(c));
        match builtin {
            Builtin::ConstAssert => {
                self.const_asserts = true;
                // the condition starts a block of its own, where evaluating it begins
                let start = self.new_block();
                self.goto(start);
                self.start(start);
                let mut ops = Vec::with_capacity(args.len());
                for a in args {
                    ops.push(self.operand(*a));
                }
                self.span = span;
                self.call(Callee::ConstAssert(start), ops, dest.clone(), false);
            }
            Builtin::SizeOf => self.assign(dest.clone(), konst(Const::SizeOf(targ))),
            Builtin::DebugAssertions => self.assign(dest.clone(), konst(Const::DebugAssertions)),
            Builtin::DevelopmentBuild => self.assign(dest.clone(), konst(Const::DevelopmentBuild)),
            Builtin::AlignOf => self.assign(dest.clone(), konst(Const::AlignOf(targ))),
            // known now for a concrete type, or once a generic function is compiled for one
            Builtin::NeedsDrop if !targ.has_param() => {
                let answer = crate::mono::needs_drop(&targ, self.env);
                self.assign(dest.clone(), konst(Const::Bool(answer)));
            }
            Builtin::IsCopy if !targ.has_param() => {
                let answer = self.env.is_copy(&targ);
                self.assign(dest.clone(), konst(Const::Bool(answer)));
            }
            Builtin::TypeId | Builtin::TypeName if !targ.has_param() => {
                let answer = crate::mono::type_const(builtin == Builtin::TypeId, &targ, self.env);
                self.assign(dest.clone(), konst(answer));
            }
            Builtin::TypeId => self.assign(dest.clone(), konst(Const::TypeId(targ))),
            Builtin::TypeName => self.assign(dest.clone(), konst(Const::TypeName(targ))),
            Builtin::NeedsDrop => self.assign(dest.clone(), konst(Const::NeedsDrop(targ))),
            Builtin::IsCopy => self.assign(dest.clone(), konst(Const::IsCopy(targ))),
            Builtin::TypeInfo => self.assign(dest.clone(), konst(Const::TypeInfo(targ))),
            Builtin::SchemaInfo => self.assign(dest.clone(), konst(Const::SchemaInfo(targ))),
            Builtin::OpenApiJson => {
                let json = match &targ {
                    Ty::Adt(id, _) => ebe_sema::schema_check::export_api_doc(self.env, *id)
                        .map(|doc| ebe_openapi::emit::emit_json_compact(&doc))
                        .unwrap_or_else(|| "{}".to_string()),
                    _ => "{}".to_string(),
                };
                self.assign(dest.clone(), konst(Const::Str(json)));
            }
            Builtin::ApiInfo => {
                if let Ty::Adt(id, _) = targ {
                    self.assign(dest.clone(), konst(Const::ApiInfo(id)));
                }
            }
            Builtin::SchemaParse | Builtin::SchemaFromStr => {
                // Validate `raw` against `schema_info::<T>()` via `core::schema::check_newtype::<Base>`
                // and build `Result::Ok(T { value: raw })` or `Result::Err(err)`.
                let base_ty = match &targ {
                    Ty::Adt(id, _) => self
                        .env
                        .adt(*id)
                        .and_then(|a| a.schema_newtype_inner().cloned())
                        .unwrap_or(Ty::Error),
                    _ => Ty::Error,
                };
                let val_local = self.raw_local(base_ty.clone());
                if builtin == Builtin::SchemaFromStr {
                    let s_op = self.operand(args[0]);
                    if let Some(str_adt) = self.env.core_type("String")
                        && let Some(from_fn) = self.env.method(str_adt, "from")
                    {
                        self.call(
                            Callee::Fn(from_fn, Vec::new()),
                            vec![s_op],
                            Place::local(val_local),
                            false,
                        );
                    }
                } else {
                    self.expr_into(args[0], &Place::local(val_local));
                }
                let val_ref = self.raw_local(Ty::reference(base_ty.clone(), false));
                self.assign(Place::local(val_ref), Rvalue::Ref(Place::local(val_local)));
                let err_ty = self
                    .env
                    .schema_type("ValidationError")
                    .map(|id| Ty::Adt(id, Vec::new()))
                    .unwrap_or(Ty::Error);
                let opt_ty = self
                    .env
                    .core_type("Option")
                    .map(|id| Ty::Adt(id, vec![err_ty.clone()]))
                    .unwrap_or(Ty::Error);
                let opt_local = self.raw_local(opt_ty);
                if let Some(check_fn) = self.env.schema_fn("check_newtype") {
                    self.call(
                        Callee::Fn(check_fn, vec![base_ty.clone()]),
                        vec![
                            Operand::Const(Const::SchemaInfo(targ.clone())),
                            Operand::Copy(Place::local(val_ref)),
                        ],
                        Place::local(opt_local),
                        false,
                    );
                }
                let discr = self.raw_local(DISCR_TY);
                self.assign(Place::local(discr), Rvalue::Discriminant(Place::local(opt_local)));
                let res_ty = place_ty(&self.locals, dest, self.env);
                let ok_bb = self.new_block();
                let err_bb = self.new_block();
                let join_bb = self.new_block();
                // Option::Some is variant 0, Option::None is variant 1
                self.terminate(Term::Switch {
                    value: Operand::Copy(Place::local(discr)),
                    cases: vec![(1, ok_bb)],
                    default: err_bb,
                });
                // Ok branch: wrap val_local in newtype struct, then Result::Ok (variant 0)
                self.start(ok_bb);
                let wrapped = self.raw_local(targ.clone());
                let val_op = if self.env.is_copy(&base_ty) {
                    Operand::Copy(Place::local(val_local))
                } else {
                    Operand::Move(Place::local(val_local))
                };
                self.assign(
                    Place::local(wrapped),
                    Rvalue::Aggregate { ty: targ.clone(), variant: None, fields: vec![val_op] },
                );
                let wrap_op = if self.env.is_copy(&targ) {
                    Operand::Copy(Place::local(wrapped))
                } else {
                    Operand::Move(Place::local(wrapped))
                };
                self.assign(
                    dest.clone(),
                    Rvalue::Aggregate {
                        ty: res_ty.clone(),
                        variant: Some(0),
                        fields: vec![wrap_op],
                    },
                );
                self.terminate(Term::Goto(join_bb));
                // Err branch: drop rejected `val_local`, extract err from Option::Some (variant 0, field 0), wrap in Result::Err (variant 1)
                self.start(err_bb);
                self.emit_drop(Place::local(val_local));
                let err_place = Place::local(opt_local).with(Proj::VariantField(0, 0));
                self.assign(
                    dest.clone(),
                    Rvalue::Aggregate {
                        ty: res_ty,
                        variant: Some(1),
                        fields: vec![Operand::Move(err_place)],
                    },
                );
                self.terminate(Term::Goto(join_bb));
                self.start(join_bb);
            }
            Builtin::Null => self.assign(dest.clone(), konst(Const::Null(Ty::ptr(targ)))),
            Builtin::CallerLocation => {
                let at = self.location();
                self.assign(dest.clone(), Rvalue::Use(at));
            }
            Builtin::FrameAddress => self.assign(dest.clone(), Rvalue::FrameAddress),
            Builtin::AppInfo(field) => {
                let address = self.raw_local(Ty::ptr(field.ty()));
                self.span = span;
                self.assign(Place::local(address), konst(Const::AppInfo(field)));
                self.assign(
                    dest.clone(),
                    Rvalue::Use(Operand::Copy(Place::local(address).with(Proj::Deref))),
                );
            }
            Builtin::SliceFromRaw | Builtin::StrFromRaw => {
                let ptr = self.operand_local(args[0]);
                let len = self.operand(args[1]);
                self.span = span;
                self.assign(
                    dest.clone(),
                    Rvalue::MakeSlice { ptr: Operand::Copy(Place::local(ptr)), len },
                );
            }
            Builtin::HashOf => {
                let r = self.operand_local(args[0]);
                let state = self.operand(args[1]);
                self.span = span;
                self.call(
                    Callee::Glue(Glue::Hash, targ),
                    vec![Operand::Copy(Place::local(r)), state],
                    dest.clone(),
                    false,
                );
            }
            Builtin::FmtInto | Builtin::DebugInto => {
                let r = self.operand_local(args[0]);
                let w = self.operand(args[1]);
                self.span = span;
                let u = self.raw_local(Ty::Unit);
                let glue = if builtin == Builtin::FmtInto { Glue::Fmt } else { Glue::Debug };
                self.call(
                    Callee::Glue(glue, targ),
                    vec![Operand::Copy(Place::local(r)), w],
                    Place::local(u),
                    false,
                );
                self.unit(dest);
            }
            Builtin::EnumFromNumber => {
                let Ty::Adt(adt, _) = &targ else { return };
                let numbers: Vec<i128> = self
                    .env
                    .adt(*adt)
                    .map_or(Vec::new(), |a| a.variants().iter().map(|v| v.value).collect());
                let from = self.ety(args[0]);
                let value = self.operand(args[0]);
                self.span = span;
                let wide = Ty::Int(IntTy::I64);
                let number = self.raw_local(wide.clone());
                self.assign(Place::local(number), Rvalue::Cast(value, from, wide));
                let option = place_ty(&self.locals, dest, self.env);
                let done = self.new_block();
                let none = self.new_block();
                let blocks: Vec<BlockIdx> = numbers.iter().map(|_| self.new_block()).collect();
                self.terminate(Term::Switch {
                    value: Operand::Copy(Place::local(number)),
                    cases: numbers
                        .iter()
                        .zip(&blocks)
                        .map(|(n, b)| (*n as i64 as u64, *b))
                        .collect(),
                    default: none,
                });
                for (index, block) in blocks.iter().enumerate() {
                    self.start(*block);
                    let variant = self.raw_local(targ.clone());
                    self.assign(
                        Place::local(variant),
                        Rvalue::Aggregate {
                            ty: targ.clone(),
                            variant: Some(index as u32),
                            fields: Vec::new(),
                        },
                    );
                    self.assign(
                        dest.clone(),
                        Rvalue::Aggregate {
                            ty: option.clone(),
                            variant: Some(0),
                            fields: vec![Operand::Copy(Place::local(variant))],
                        },
                    );
                    self.goto(done);
                }
                self.start(none);
                self.assign(
                    dest.clone(),
                    Rvalue::Aggregate { ty: option.clone(), variant: Some(1), fields: Vec::new() },
                );
                self.goto(done);
                self.start(done);
            }
            Builtin::Forget => {
                let op = self.operand(args[0]);
                self.span = span;
                if let Operand::Move(p) = op {
                    self.push(Stmt::Forget(p.local));
                }
                self.unit(dest);
            }
            Builtin::DropInPlace => {
                let pointer = self.operand_local(args[0]);
                self.span = span;
                self.emit_drop(Place::local(pointer).with(Proj::Deref));
                self.unit(dest);
            }
            Builtin::Clone => {
                let r = self.operand(args[0]);
                self.span = span;
                self.call(Callee::Glue(Glue::Clone, targ), vec![r], dest.clone(), false);
            }
            Builtin::Len => {
                let aty = self.ety(args[0]);
                if let Ty::Array(_, n) = aty {
                    self.assign(dest.clone(), konst(Const::Int(n as i128, Ty::USIZE)));
                } else {
                    let p = self.place(args[0]);
                    self.span = span;
                    self.assign(dest.clone(), Rvalue::Len(p));
                }
            }
            Builtin::DataPtr => {
                let v = self.operand(args[0]);
                self.span = span;
                self.assign(dest.clone(), Rvalue::DataPtr(v));
            }
            Builtin::Bytes => {
                // `str` and `[u8]` share a representation.
                let v = self.operand(args[0]);
                self.span = span;
                self.assign(dest.clone(), Rvalue::Use(v));
            }
            Builtin::ArrayAsSlice => {
                // the argument is `&[T; N]`
                let rty = self.ety(args[0]);
                let n = match &rty {
                    Ty::Ref(inner, _) => match &**inner {
                        Ty::Array(_, n) => *n,
                        _ => 0,
                    },
                    _ => 0,
                };
                let r = self.operand(args[0]);
                self.span = span;
                let ptr = self.raw_local(Ty::ptr(targ.clone()));
                self.assign(Place::local(ptr), Rvalue::Cast(r, rty, Ty::ptr(targ)));
                self.assign(
                    dest.clone(),
                    Rvalue::MakeSlice {
                        ptr: Operand::Copy(Place::local(ptr)),
                        len: Operand::Const(Const::Int(n as i128, Ty::USIZE)),
                    },
                );
            }
            Builtin::PtrOffset | Builtin::PtrAdd => {
                let p = self.operand_local(args[0]);
                let off = self.operand(args[1]);
                self.span = span;
                self.assign(
                    dest.clone(),
                    Rvalue::PtrOffset {
                        ptr: Operand::Copy(Place::local(p)),
                        offset: off,
                        elem: targ,
                    },
                );
            }
            Builtin::PtrRead => {
                let p = self.operand_local(args[0]);
                self.span = span;
                self.assign(
                    dest.clone(),
                    Rvalue::Use(Operand::Copy(Place::local(p).with(Proj::Deref))),
                );
            }
            Builtin::PtrWrite => {
                let p = self.operand_local(args[0]);
                let v = self.operand(args[1]);
                self.span = span;
                self.assign(Place::local(p).with(Proj::Deref), Rvalue::Use(v));
                self.unit(dest);
            }
            Builtin::Atomic(op) => {
                let ptr = self.operand(args[0]);
                let values: Vec<Operand> = args[1..].iter().map(|a| self.operand(*a)).collect();
                self.span = span;
                self.assign(dest.clone(), Rvalue::Atomic { op, ty: targ, ptr, args: values });
            }
            Builtin::Int(op) => {
                let values: Vec<Operand> = args.iter().map(|a| self.operand(*a)).collect();
                self.span = span;
                self.assign(dest.clone(), Rvalue::Int { op, ty: targ, args: values });
            }
            Builtin::Simd(op) => {
                let values: Vec<Operand> = args.iter().map(|a| self.operand(*a)).collect();
                self.span = span;
                self.assign(dest.clone(), Rvalue::Simd { op, ty: targ, args: values });
            }
            Builtin::PtrIsNull => {
                let pty = self.ety(args[0]);
                let p = self.operand(args[0]);
                self.span = span;
                self.assign(
                    dest.clone(),
                    Rvalue::BinOp(BinOp::Eq, p, Operand::Const(Const::Null(pty))),
                );
            }
        }
    }

    fn lower_try(
        &mut self,
        inner: ExprId,
        is_option: bool,
        wrap: &Option<(DefId, Vec<Ty>, u32)>,
        dest: &Place,
        span: Span,
    ) {
        let ity = self.ety(inner);
        let t = self.temp(&ity);
        self.expr_into(inner, &Place::local(t));
        self.span = span;
        let d = self.raw_local(DISCR_TY);
        self.assign(Place::local(d), Rvalue::Discriminant(Place::local(t)));
        let ok = self.new_block();
        let fail = self.new_block();
        self.terminate(Term::Switch {
            value: Operand::Copy(Place::local(d)),
            cases: vec![(0, ok)],
            default: fail,
        });

        // failure: build the function's return value and leave
        self.start(fail);
        let ret_ty = self.hir.ret_ty.clone();
        if is_option {
            self.assign(
                Place::local(RETURN),
                Rvalue::Aggregate { ty: ret_ty, variant: Some(1), fields: Vec::new() },
            );
        } else {
            let payload = Operand::Copy(Place::local(t).with(Proj::VariantField(1, 0)));
            let err = match wrap {
                Some((adt, targs, variant)) => {
                    let wrapped_ty = Ty::Adt(*adt, targs.clone());
                    let w = self.raw_local(wrapped_ty.clone());
                    self.assign(
                        Place::local(w),
                        Rvalue::Aggregate {
                            ty: wrapped_ty,
                            variant: Some(*variant),
                            fields: vec![payload],
                        },
                    );
                    Operand::Move(Place::local(w))
                }
                None => payload,
            };
            self.assign(
                Place::local(RETURN),
                Rvalue::Aggregate { ty: ret_ty, variant: Some(1), fields: vec![err] },
            );
        }
        self.push(Stmt::Forget(t));
        self.exit_to(0);
        self.terminate(Term::Return);

        // success: unwrap the payload
        self.start(ok);
        self.span = span;
        self.assign(
            dest.clone(),
            Rvalue::Use(Operand::Copy(Place::local(t).with(Proj::VariantField(0, 0)))),
        );
        self.push(Stmt::Forget(t));
    }

    fn lower_format(
        &mut self,
        kind: FormatKind,
        pieces: &[String],
        args: &[ExprId],
        specs: &[FormatSpec],
        dest: &Place,
        span: Span,
    ) {
        let Some(lang) = self.lang else {
            self.error(span, "formatting needs the core library, which is not available");
            return;
        };
        let string_ty = Ty::Adt(lang.string, Vec::new());
        if matches!(kind, FormatKind::AssertEq | FormatKind::AssertNe) {
            self.lower_assert_cmp(kind == FormatKind::AssertNe, args, dest, span, lang);
            return;
        }
        let mut args = args;
        let mut after_assert = None;
        if kind == FormatKind::Assert {
            let c = self.cond(args[0]);
            args = &args[1..];
            let ok = self.new_block();
            let fail = self.new_block();
            self.terminate(Term::Switch {
                value: Operand::Copy(Place::local(c)),
                cases: vec![(0, fail)],
                default: ok,
            });
            self.start(fail);
            after_assert = Some(ok);
        }
        self.span = span;
        let (s, sref) = if kind == FormatKind::FormatInto {
            // the text goes to the caller's string
            let out = self.operand_local(args[0]);
            args = &args[1..];
            (out, out)
        } else {
            let s = self.temp(&string_ty);
            self.call(Callee::Fn(lang.string_new, Vec::new()), Vec::new(), Place::local(s), false);
            let sref = self.raw_local(Ty::reference(string_ty.clone(), true));
            self.assign(Place::local(sref), Rvalue::Ref(Place::local(s)));
            (s, sref)
        };
        let newline = matches!(kind, FormatKind::Println | FormatKind::Eprintln);
        for (i, piece) in pieces.iter().enumerate() {
            let mut text = piece.clone();
            if newline && i + 1 == pieces.len() {
                text.push('\n');
            }
            if !text.is_empty() {
                let u = self.raw_local(Ty::Unit);
                self.span = span;
                self.call(
                    Callee::Fn(lang.string_push_str, Vec::new()),
                    vec![Operand::Copy(Place::local(sref)), Operand::Const(Const::Str(text))],
                    Place::local(u),
                    false,
                );
            }
            if let Some(arg) = args.get(i) {
                if let Some(spec) = specs.get(i).filter(|s| !s.is_plain()) {
                    self.format_with_spec(spec, *arg, sref, lang, span);
                    continue;
                }
                let glue =
                    if specs.get(i).is_some_and(|s| s.debug) { Glue::Debug } else { Glue::Fmt };
                let aty = self.ety(*arg);
                let p = self.place(*arg);
                let r = self.ref_of(p, aty.clone(), false);
                let u = self.raw_local(Ty::Unit);
                self.span = span;
                self.call(
                    Callee::Glue(glue, aty),
                    vec![r, Operand::Copy(Place::local(sref))],
                    Place::local(u),
                    false,
                );
            }
        }
        self.span = span;
        if kind == FormatKind::FormatInto {
            self.unit(dest);
            return;
        }
        if kind == FormatKind::Format {
            self.assign(dest.clone(), Rvalue::Use(Operand::Move(Place::local(s))));
            return;
        }
        let r = self.ref_of(Place::local(s), string_ty, false);
        let view = self.raw_local(Ty::Str);
        self.call(Callee::Fn(lang.string_as_str, Vec::new()), vec![r], Place::local(view), false);
        let view = Operand::Copy(Place::local(view));
        match kind {
            FormatKind::Print | FormatKind::Println => {
                let u = self.raw_local(Ty::Unit);
                self.call(
                    Callee::Fn(lang.print_str, Vec::new()),
                    vec![view],
                    Place::local(u),
                    false,
                );
                self.unit(dest);
            }
            FormatKind::Eprint | FormatKind::Eprintln => {
                let u = self.raw_local(Ty::Unit);
                self.call(
                    Callee::Fn(lang.eprint_str, Vec::new()),
                    vec![view],
                    Place::local(u),
                    false,
                );
                self.unit(dest);
            }
            _ => {
                let never = self.raw_local(Ty::Never);
                let at = self.location();
                self.call(
                    Callee::Fn(lang.panic_str, Vec::new()),
                    vec![view, at],
                    Place::local(never),
                    true,
                );
                if let Some(ok) = after_assert {
                    self.start(ok);
                    self.span = span;
                    self.unit(dest);
                }
            }
        }
    }

    /// Append one value to the string behind `out` the way its placeholder asks: the value
    /// is written to a string of its own, which is then padded into `out`.
    fn format_with_spec(
        &mut self,
        spec: &FormatSpec,
        arg: ExprId,
        out: LocalIdx,
        lang: &LangItems,
        span: Span,
    ) {
        let aty = self.ety(arg);
        let string_ty = Ty::Adt(lang.string, Vec::new());
        let copy = |l: LocalIdx| Operand::Copy(Place::local(l));
        let int = |n: u32, ty: Ty| Operand::Const(Const::Int(n as i128, ty));
        let text = self.temp(&string_ty);
        self.span = span;
        self.call(Callee::Fn(lang.string_new, Vec::new()), Vec::new(), Place::local(text), false);
        let text_ref =
            self.temp_op(Rvalue::Ref(Place::local(text)), Ty::reference(string_ty.clone(), true));
        let unit = self.raw_local(Ty::Unit);
        if let Some((radix, upper)) = spec.radix {
            // the bits of the value, widened; `fmt_radix` keeps as many as the type has
            let bits = match &aty {
                Ty::Int(i) => i.bits(),
                _ => 64,
            };
            let value = self.operand_local(arg);
            self.span = span;
            let wide = self.temp_op(Rvalue::Cast(copy(value), aty.clone(), Ty::U64), Ty::U64);
            let u32_ty = Ty::Int(IntTy::U32);
            self.call(
                Callee::Fn(lang.fmt_radix, Vec::new()),
                vec![
                    copy(text_ref),
                    copy(wide),
                    int(bits, u32_ty.clone()),
                    int(radix, u32_ty),
                    Operand::Const(Const::Bool(upper)),
                    Operand::Const(Const::Bool(spec.alternate)),
                ],
                Place::local(unit),
                false,
            );
        } else if let Some(upper) = spec.exp {
            let value = self.operand_local(arg);
            self.span = span;
            let f64_ty = Ty::Float(ebe_sema::ty::FloatTy::F64);
            let single = matches!(aty, Ty::Float(ebe_sema::ty::FloatTy::F32));
            let wide = self.temp_op(Rvalue::Cast(copy(value), aty.clone(), f64_ty.clone()), f64_ty);
            self.call(
                Callee::Fn(lang.fmt_float_exp, Vec::new()),
                vec![
                    copy(text_ref),
                    copy(wide),
                    int(spec.precision.unwrap_or(0), Ty::USIZE),
                    Operand::Const(Const::Bool(spec.precision.is_some())),
                    Operand::Const(Const::Bool(upper)),
                    Operand::Const(Const::Bool(single)),
                ],
                Place::local(unit),
                false,
            );
        } else if let Some(precision) = spec.precision {
            let value = self.operand_local(arg);
            self.span = span;
            let f64_ty = Ty::Float(ebe_sema::ty::FloatTy::F64);
            let wide = self.temp_op(Rvalue::Cast(copy(value), aty.clone(), f64_ty.clone()), f64_ty);
            self.call(
                Callee::Fn(lang.fmt_float_fixed, Vec::new()),
                vec![copy(text_ref), copy(wide), int(precision, Ty::USIZE)],
                Place::local(unit),
                false,
            );
        } else {
            let place = self.place(arg);
            let r = self.ref_of(place, aty.clone(), false);
            self.span = span;
            let glue = if spec.debug { Glue::Debug } else { Glue::Fmt };
            self.call(
                Callee::Glue(glue, aty.clone()),
                vec![r, copy(text_ref)],
                Place::local(unit),
                false,
            );
        }
        let r = self.ref_of(Place::local(text), string_ty, false);
        let view = self.raw_local(Ty::Str);
        self.call(Callee::Fn(lang.string_as_str, Vec::new()), vec![r], Place::local(view), false);
        // numbers line up on the right unless told otherwise
        let numeric = matches!(aty, Ty::Int(_) | Ty::Float(_));
        let align = match spec.align.unwrap_or(if numeric { Align::Right } else { Align::Left }) {
            Align::Left => 0,
            Align::Right => 1,
            Align::Center => 2,
        };
        let done = self.raw_local(Ty::Unit);
        self.call(
            Callee::Fn(lang.fmt_pad, Vec::new()),
            vec![
                copy(out),
                copy(view),
                int(spec.width.unwrap_or(0), Ty::USIZE),
                int(align, Ty::U8),
                Operand::Const(Const::Char(spec.fill.unwrap_or(' '))),
                Operand::Const(Const::Bool(spec.zero)),
            ],
            Place::local(done),
            false,
        );
    }

    /// The call and its argument when `id` is a view the checker put around a value: it has the
    /// span of what it views, which a call written in the source does not.
    fn inserted_view(&self, id: ExprId) -> Option<(Callee, ExprId)> {
        let ExprKind::Call { callee: hir::Callee::Fn(func, targs), args } = &self.hir.expr(id).kind
        else {
            return None;
        };
        match args.as_slice() {
            [viewed] if self.hir.expr(*viewed).span == self.hir.expr(id).span => {
                Some((Callee::Fn(*func, targs.clone()), *viewed))
            }
            _ => None,
        }
    }

    /// `assert_eq(a, b)` / `assert_ne(a, b)`, with a message as a third argument when one was
    /// given: compare, and on failure let `core::assert_failed` report both values.
    fn lower_assert_cmp(
        &mut self,
        negate: bool,
        args: &[ExprId],
        dest: &Place,
        span: Span,
        lang: &LangItems,
    ) {
        let ty = self.ety(args[0]);
        // A `String` on the left that is compared as text is viewed only after the right side
        // has run, as in `compared`.
        let (left, right) = match self.inserted_view(args[0]) {
            Some((as_str, string)) => {
                let string = self.operand(string);
                let right = self.place(args[1]);
                self.span = span;
                let view = self.raw_local(Ty::Str);
                self.call(as_str, vec![string], Place::local(view), false);
                (Place::local(view), right)
            }
            None => (self.place(args[0]), self.place(args[1])),
        };
        self.span = span;
        let equal = self.raw_local(Ty::Bool);
        if ty == Ty::Unit {
            self.assign(Place::local(equal), Rvalue::Use(Operand::Const(Const::Bool(true))));
        } else if Self::is_primitive(&ty) {
            let (l, r) = (Operand::Copy(left.clone()), Operand::Copy(right.clone()));
            self.assign(Place::local(equal), Rvalue::BinOp(BinOp::Eq, l, r));
        } else {
            let l = self.ref_of(left.clone(), ty.clone(), false);
            let r = self.ref_of(right.clone(), ty.clone(), false);
            self.call(Callee::Glue(Glue::Eq, ty.clone()), vec![l, r], Place::local(equal), false);
        }
        let ok = self.new_block();
        let fail = self.new_block();
        let (when_equal, when_different) = if negate { (fail, ok) } else { (ok, fail) };
        self.terminate(Term::Switch {
            value: Operand::Copy(Place::local(equal)),
            cases: vec![(0, when_different)],
            default: when_equal,
        });
        self.start(fail);
        // the message is made only when it is needed
        let message = match args.get(2) {
            Some(text) => {
                let string_ty = Ty::Adt(lang.string, Vec::new());
                let owned = self.operand_local(*text);
                self.span = span;
                let r = self.ref_of(Place::local(owned), string_ty, false);
                let view = self.raw_local(Ty::Str);
                self.call(
                    Callee::Fn(lang.string_as_str, Vec::new()),
                    vec![r],
                    Place::local(view),
                    false,
                );
                Operand::Copy(Place::local(view))
            }
            None => Operand::Const(Const::Str(String::new())),
        };
        self.span = span;
        let op = if negate { "!=" } else { "==" };
        let l = self.ref_of(left, ty.clone(), false);
        let r = self.ref_of(right, ty.clone(), false);
        let never = self.raw_local(Ty::Never);
        let at = self.location();
        self.call(
            Callee::Fn(lang.assert_failed, vec![ty.clone()]),
            vec![Operand::Const(Const::Str(op.to_string())), l, r, message, at],
            Place::local(never),
            true,
        );
        self.start(ok);
        self.span = span;
        self.unit(dest);
    }

    // --- patterns ---------------------------------------------------------------------------

    fn lower_match(&mut self, scrutinee: ExprId, arms: &[Arm], dest: &Place) {
        let sty = self.ety(scrutinee);
        let span = self.hir.expr(scrutinee).span;
        let place = if self.hir.expr(scrutinee).kind.is_place() {
            self.place(scrutinee)
        } else {
            let t = self.temp(&sty);
            self.expr_into(scrutinee, &Place::local(t));
            Place::local(t)
        };
        let join = self.new_block();
        for arm in arms {
            let next = self.new_block();
            self.span = self.hir.pat(arm.pat).span;
            self.test_pat(arm.pat, &place, next);
            self.scopes.push(Vec::new());
            debug_assert!(
                self.hir.has_errors || !(arm.guard.is_some() && self.pat_moves(arm.pat)),
                "sema must reject moving patterns on guarded match arms"
            );
            self.bind_pat(arm.pat, &place);
            if let Some(guard) = arm.guard {
                let passed = self.cond(guard);
                let taken = self.new_block();
                let declined = self.new_block();
                self.terminate(Term::Switch {
                    value: Operand::Copy(Place::local(passed)),
                    cases: vec![(0, declined)],
                    default: taken,
                });
                // the guard said no: leave the arm and try the next one
                self.start(declined);
                self.exit_to(self.scopes.len() - 1);
                self.goto(next);
                self.start(taken);
            }
            self.expr_into(arm.body, dest);
            self.pop_scope();
            self.goto(join);
            self.start(next);
        }
        self.span = span;
        self.terminate(Term::Unreachable);
        self.start(join);
    }

    fn field_place(place: &Place, variant: Option<u32>, index: u32) -> Place {
        match variant {
            Some(v) => place.with(Proj::VariantField(v, index)),
            None => place.with(Proj::Field(index)),
        }
    }

    /// Emit the checks for a pattern; control continues in the current block on success and
    /// jumps to `fail` otherwise.
    fn test_pat(&mut self, pat: PatId, place: &Place, fail: BlockIdx) {
        let p = self.hir.pat(pat);
        match &p.kind {
            PatKind::Wild | PatKind::Bind { .. } | PatKind::Error => {}
            PatKind::Deref(inner) => self.test_pat(*inner, &place.with(Proj::Deref), fail),
            PatKind::Or(alternatives) => {
                let matched = self.new_block();
                for alt in alternatives {
                    let other = self.new_block();
                    self.test_pat(*alt, place, other);
                    self.goto(matched);
                    self.start(other);
                }
                self.goto(fail);
                self.start(matched);
            }
            PatKind::Range { low, high, inclusive } => {
                let konst = |lit: &Lit| match lit {
                    Lit::Char(c) => Const::Char(*c),
                    Lit::Int(v) => Const::Int(*v, p.ty.clone()),
                    _ => Const::Int(0, p.ty.clone()),
                };
                let checks =
                    [(BinOp::Ge, low), (if *inclusive { BinOp::Le } else { BinOp::Lt }, high)];
                for (op, bound) in checks {
                    let inside = self.raw_local(Ty::Bool);
                    self.assign(
                        Place::local(inside),
                        Rvalue::BinOp(
                            op,
                            Operand::Copy(place.clone()),
                            Operand::Const(konst(bound)),
                        ),
                    );
                    let ok = self.new_block();
                    self.terminate(Term::Switch {
                        value: Operand::Copy(Place::local(inside)),
                        cases: vec![(0, fail)],
                        default: ok,
                    });
                    self.start(ok);
                }
            }
            PatKind::Lit(lit) => {
                let ok = self.new_block();
                match lit {
                    // a float matches the number it equals: `-0.0` matches `0.0`, `NaN` nothing
                    Lit::Float(bits) => {
                        let cmp = self.raw_local(Ty::Bool);
                        self.assign(
                            Place::local(cmp),
                            Rvalue::BinOp(
                                BinOp::Eq,
                                Operand::Copy(place.clone()),
                                Operand::Const(Const::Float(*bits, p.ty.clone())),
                            ),
                        );
                        self.terminate(Term::Switch {
                            value: Operand::Copy(Place::local(cmp)),
                            cases: vec![(0, fail)],
                            default: ok,
                        });
                    }
                    Lit::Str(s) => {
                        let lit_local = self.raw_local(Ty::Str);
                        self.assign(
                            Place::local(lit_local),
                            Rvalue::Use(Operand::Const(Const::Str(s.clone()))),
                        );
                        let a = self.ref_of(place.clone(), Ty::Str, false);
                        let b = self.ref_of(Place::local(lit_local), Ty::Str, false);
                        let cmp = self.raw_local(Ty::Bool);
                        self.call(
                            Callee::Glue(Glue::Eq, Ty::Str),
                            vec![a, b],
                            Place::local(cmp),
                            false,
                        );
                        self.terminate(Term::Switch {
                            value: Operand::Copy(Place::local(cmp)),
                            cases: vec![(0, fail)],
                            default: ok,
                        });
                    }
                    _ => {
                        let bits = match lit {
                            Lit::Int(v) => {
                                let width = match &p.ty {
                                    Ty::Int(i) => i.bits(),
                                    _ => 64,
                                };
                                let mask = if width >= 64 { u64::MAX } else { (1u64 << width) - 1 };
                                (*v as u64) & mask
                            }
                            Lit::Bool(b) => *b as u64,
                            Lit::Char(c) => *c as u64,
                            _ => 0,
                        };
                        self.terminate(Term::Switch {
                            value: Operand::Copy(place.clone()),
                            cases: vec![(bits, ok)],
                            default: fail,
                        });
                    }
                }
                self.start(ok);
            }
            PatKind::Adt { adt, variant, fields } => {
                if let Some(v) = variant {
                    let n_variants = self.env.adt(*adt).map_or(0, |a| a.variants().len());
                    if n_variants > 1 {
                        let d = self.raw_local(DISCR_TY);
                        self.assign(Place::local(d), Rvalue::Discriminant(place.clone()));
                        let ok = self.new_block();
                        self.terminate(Term::Switch {
                            value: Operand::Copy(Place::local(d)),
                            cases: vec![(*v as u64, ok)],
                            default: fail,
                        });
                        self.start(ok);
                    }
                }
                for (index, sub) in fields {
                    let fp = Self::field_place(place, *variant, *index);
                    self.test_pat(*sub, &fp, fail);
                }
            }
        }
    }

    /// Does binding this pattern move a non-copy value out of the matched place?
    fn pat_moves(&self, pat: PatId) -> bool {
        let p = self.hir.pat(pat);
        match &p.kind {
            PatKind::Bind { by_ref: None, .. } => self.droppable(&p.ty),
            PatKind::Adt { fields, .. } => fields.iter().any(|f| self.pat_moves(f.1)),
            _ => false,
        }
    }

    fn bind_pat(&mut self, pat: PatId, place: &Place) {
        let moves = self.pat_moves(pat);
        let span = self.hir.pat(pat).span;
        if moves && !place.proj.is_empty() {
            let msg = if let Some((name, _)) = self.captured_root(place) {
                format!(
                    "a closure cannot give away a value out of `{name}`: {}, or match on `&{name}`",
                    self.why_kept()
                )
            } else if place.proj.iter().any(|p| matches!(p, Proj::Deref | Proj::Index(_))) {
                "this pattern moves a value out of borrowed content; match on a reference instead \
                 (for example `match &value`)"
                    .to_string()
            } else {
                "this pattern moves a value out of a field; match on a reference to the field \
                 instead (for example `match &value.field`)"
                    .to_string()
            };
            self.error(span, msg);
        }
        self.bind_rec(pat, place);
        if moves && place.proj.is_empty() {
            self.drop_rest(pat, place);
            self.push(Stmt::Forget(place.local));
        }
    }

    fn bind_rec(&mut self, pat: PatId, place: &Place) {
        let p = self.hir.pat(pat);
        self.span = p.span;
        match &p.kind {
            PatKind::Bind { local, by_ref: Some(_) } => {
                let l = self.declare_local(*local);
                self.assign(Place::local(l), Rvalue::Ref(place.clone()));
                self.register_named(l);
            }
            PatKind::Bind { local, by_ref: None } => {
                let l = self.declare_local(*local);
                self.assign(Place::local(l), Rvalue::Use(Operand::Copy(place.clone())));
                self.register_named(l);
            }
            PatKind::Adt { variant, fields, .. } => {
                for (index, sub) in fields {
                    let fp = Self::field_place(place, *variant, *index);
                    self.bind_rec(*sub, &fp);
                }
            }
            PatKind::Deref(inner) => self.bind_rec(*inner, &place.with(Proj::Deref)),
            PatKind::Wild
            | PatKind::Lit(_)
            | PatKind::Or(_)
            | PatKind::Range { .. }
            | PatKind::Error => {}
        }
    }

    /// After a destructuring move, drop every part of the value the pattern did not bind.
    fn drop_rest(&mut self, pat: PatId, place: &Place) {
        let p = self.hir.pat(pat);
        let pty = p.ty.clone();
        match &p.kind {
            // alternatives bind nothing, so whatever they matched stays behind like a `_`
            PatKind::Wild | PatKind::Or(_) => {
                if self.droppable(&pty) {
                    self.emit_drop(place.clone());
                }
            }
            PatKind::Adt { adt, variant, fields } => {
                let Some(def) = self.env.adt(*adt) else { return };
                if def.drop_fn.is_some() {
                    self.error(
                        p.span,
                        format!(
                            "cannot move out of `{}` in a pattern because it has a `drop` method",
                            def.name
                        ),
                    );
                    return;
                }
                let targs = match &pty {
                    Ty::Adt(_, targs) => targs.clone(),
                    _ => Vec::new(),
                };
                let decl: Vec<Ty> =
                    def.fields(*variant).iter().map(|f| f.ty.subst(&targs)).collect();
                for (i, fty) in decl.iter().enumerate() {
                    let fp = Self::field_place(place, *variant, i as u32);
                    match fields.iter().find(|f| f.0 == i as u32) {
                        Some((_, sub)) => self.drop_rest(*sub, &fp),
                        None => {
                            if self.droppable(fty) {
                                self.emit_drop(fp);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
