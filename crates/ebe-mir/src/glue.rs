//! Compiler-derived operations: structural `==`, ordering, hashing, formatting, cloning and
//! dropping for every type, generated as MIR per concrete type.
//!
//! Types that implement `Eq`, `Ord`, `Hash`, `Fmt` or `Clone` dispatch to their own impl;
//! all other types are handled structurally.

use ebe_sema::hir::{BinOp, IntOp};
use ebe_sema::item_tree::VariantKind;
use ebe_sema::scope::{AdtDef, AdtKind, Env, PROCESS, TESTING};
use ebe_sema::ty::{DefId, FloatTy, IntTy, Ty};

use crate::build::DISCR_TY;
use crate::mir::*;
use crate::mono::{Instance, needs_drop};

/// Core library functions used by generated glue.
#[derive(Debug, Clone, serde::Serialize)]
pub struct GlueLang {
    pub string: DefId,
    pub push_str: DefId,
    pub str_eq: DefId,
    pub slice_eq: DefId,
    pub str_cmp: DefId,
    pub slice_cmp: DefId,
    /// `core::Ordering`, what comparing two values gives.
    pub ordering: DefId,
    /// The types of `core` whose `Ord` impl compares what they hold.
    pub vec: DefId,
    pub boxed: DefId,
    pub reverse: DefId,
    pub hash_mix: DefId,
    pub hash_str: DefId,
    pub slice_hash: DefId,
    pub fmt_int: DefId,
    pub fmt_uint: DefId,
    pub fmt_float: DefId,
    pub fmt_float32: DefId,
    pub fmt_bool: DefId,
    pub fmt_char: DefId,
    pub fmt_ptr: DefId,
    pub fmt_slice: DefId,
    pub fmt_str_debug: DefId,
    pub fmt_char_debug: DefId,
    pub fmt_slice_debug: DefId,
    pub report_main: DefId,
    /// `core::process::report_exit_code` and `report_exit_result`, for a `main` that
    /// returns an `ExitCode`.
    pub report_exit_code: Option<DefId>,
    pub report_exit_result: Option<DefId>,
    pub exit_code: Option<DefId>,
    pub collect_args: DefId,
    pub test_index: DefId,
    /// `core::testing`: `Test`, and what starts and ends a test.
    pub test_type: Option<DefId>,
    pub test_begin: Option<DefId>,
    pub test_finish: Option<DefId>,
    pub test_finish_result: Option<DefId>,
    /// `core::hot::start`: what a hot build's `main` calls first, to let patches in.
    pub hot_start: Option<DefId>,
    /// `core::main_started`: what `main` calls first, which in a development build has a
    /// stack overflow reported.
    pub main_started: Option<DefId>,
    /// `core::main_returned`: what `main` calls with the exit code once the program's own
    /// `main` has returned, which reports leaked memory in a development build.
    pub main_returned: Option<DefId>,
    /// `core::panic_bounds` and `panic_range`, which the checks of indexing and slicing
    /// call: a function built without them has the checks taken out.
    pub panic_bounds: Option<DefId>,
    pub panic_range: Option<DefId>,
    /// `core::panic_overflow`, which the checks of `+`, `-`, `*` and negation call.
    pub panic_overflow: Option<DefId>,
    /// `core::coverage_register`, which a function built with coverage calls the first time
    /// it runs, and `core::coverage_write`, which the entry point calls before it returns
    /// when `coverage` says the build counts.
    pub coverage_register: Option<DefId>,
    pub coverage_write: Option<DefId>,
    /// Set by the caller, not found: the program's own functions count what runs.
    pub coverage: bool,
    /// Core hooks for runtime tracing.
    pub trace_init: Option<DefId>,
    pub trace_enter: Option<DefId>,
    pub trace_exit: Option<DefId>,
    pub trace_write: Option<DefId>,
    /// Set by the caller, not found: the program's own functions record enter/exit timestamps.
    pub trace: bool,
}

impl GlueLang {
    pub fn find(env: &Env) -> Result<GlueLang, String> {
        let f = |name: &str| {
            env.core_fn(name).ok_or_else(|| format!("the core library is missing `{name}`"))
        };
        let string = env
            .core_type("String")
            .ok_or_else(|| "the core library is missing `String`".to_string())?;
        Ok(GlueLang {
            string,
            push_str: env
                .method(string, "push_str")
                .ok_or_else(|| "the core library is missing `String::push_str`".to_string())?,
            str_eq: f("str_eq")?,
            slice_eq: f("slice_eq")?,
            str_cmp: f("str_cmp")?,
            slice_cmp: f("slice_cmp")?,
            ordering: env
                .core_type("Ordering")
                .ok_or_else(|| "the core library is missing `Ordering`".to_string())?,
            vec: env
                .core_type("Vec")
                .ok_or_else(|| "the core library is missing `Vec`".to_string())?,
            boxed: env
                .core_type("Box")
                .ok_or_else(|| "the core library is missing `Box`".to_string())?,
            reverse: env
                .core_type("Reverse")
                .ok_or_else(|| "the core library is missing `Reverse`".to_string())?,
            hash_mix: f("hash_mix")?,
            hash_str: f("hash_str")?,
            slice_hash: f("slice_hash")?,
            fmt_int: f("fmt_int")?,
            fmt_uint: f("fmt_uint")?,
            fmt_float: f("fmt_float")?,
            fmt_float32: f("fmt_float32")?,
            fmt_bool: f("fmt_bool")?,
            fmt_char: f("fmt_char")?,
            fmt_ptr: f("fmt_ptr")?,
            fmt_slice: f("fmt_slice")?,
            fmt_str_debug: f("fmt_str_debug")?,
            fmt_char_debug: f("fmt_char_debug")?,
            fmt_slice_debug: f("fmt_slice_debug")?,
            report_main: f("report_main")?,
            report_exit_code: env.core_package_fn(PROCESS, "report_exit_code"),
            report_exit_result: env.core_package_fn(PROCESS, "report_exit_result"),
            exit_code: env.core_package_type(PROCESS, "ExitCode"),
            collect_args: f("collect_args")?,
            test_index: f("test_index")?,
            test_type: env.core_package_type(TESTING, "Test"),
            test_begin: env.core_package_fn(TESTING, "begin"),
            test_finish: env.core_package_fn(TESTING, "finish"),
            test_finish_result: env.core_package_fn(TESTING, "finish_result"),
            hot_start: env.core_package_fn("core/hot", "start"),
            main_started: env.core_fn("main_started"),
            main_returned: env.core_fn("main_returned"),
            panic_bounds: env.core_fn("panic_bounds"),
            panic_range: env.core_fn("panic_range"),
            panic_overflow: env.core_fn("panic_overflow"),
            coverage_register: env.core_fn("coverage_register"),
            coverage_write: env.core_fn("coverage_write"),
            coverage: false,
            trace_init: env.core_fn("trace_init"),
            trace_enter: env.core_fn("trace_enter"),
            trace_exit: env.core_fn("trace_exit"),
            trace_write: env.core_fn("trace_write"),
            trace: false,
        })
    }
}

/// Small helper for building MIR by hand.
struct G {
    locals: Vec<LocalDecl>,
    blocks: Vec<Block>,
    cur: BlockIdx,
}

fn copy(l: LocalIdx) -> Operand {
    Operand::Copy(Place::local(l))
}

fn deref(l: LocalIdx) -> Place {
    Place::local(l).with(Proj::Deref)
}

impl G {
    fn new(params: Vec<Ty>, ret: Ty) -> G {
        let mut g = G { locals: Vec::new(), blocks: Vec::new(), cur: 0 };
        g.local(ret);
        for p in params {
            g.local(p);
        }
        g.block();
        g
    }

    fn local(&mut self, ty: Ty) -> LocalIdx {
        self.locals.push(LocalDecl { ty, name: None, span: (0, 0) });
        self.locals.len() as LocalIdx - 1
    }

    fn block(&mut self) -> BlockIdx {
        self.blocks.push(Block {
            stmts: Vec::new(),
            spans: Vec::new(),
            term: Term::Unreachable,
            term_span: (0, 0),
        });
        self.blocks.len() as BlockIdx - 1
    }

    fn start(&mut self, b: BlockIdx) {
        self.cur = b;
    }

    fn assign(&mut self, place: Place, rv: Rvalue) {
        let block = &mut self.blocks[self.cur as usize];
        block.stmts.push(Stmt::Assign(place, rv));
        block.spans.push((0, 0));
    }

    fn set(&mut self, local: LocalIdx, rv: Rvalue) {
        self.assign(Place::local(local), rv);
    }

    fn term(&mut self, term: Term) {
        self.blocks[self.cur as usize].term = term;
    }

    fn goto(&mut self, b: BlockIdx) {
        self.term(Term::Goto(b));
    }

    /// Call into a fresh local of type `ret` and continue in a new block.
    fn call(&mut self, callee: Callee, args: Vec<Operand>, ret: Ty) -> LocalIdx {
        let dest = self.local(ret);
        self.call_into(callee, args, Place::local(dest));
        dest
    }

    fn call_into(&mut self, callee: Callee, args: Vec<Operand>, dest: Place) {
        let next = self.block();
        self.term(Term::Call { callee, args, dest, target: Some(next) });
        self.start(next);
    }

    fn drop_place(&mut self, place: Place) {
        let next = self.block();
        self.term(Term::Drop { place, target: next });
        self.start(next);
    }

    fn ref_to(&mut self, place: Place, ty: Ty) -> Operand {
        let r = self.local(Ty::reference(ty, false));
        self.set(r, Rvalue::Ref(place));
        copy(r)
    }

    fn finish(self, name: String, arg_count: u32) -> Body {
        Body {
            def: DefId { file: ebe_sema::ty::FileId(u32::MAX), index: 0 },
            name,
            generics: Vec::new(),
            locals: self.locals,
            arg_count,
            blocks: self.blocks,
            span: (0, 0),
            projections: false,
            lines: Lines::default(),
            c_abi: false,
            refs_may_leave: false,
            const_asserts: false,
        }
    }
}

fn field_place(base: &Place, variant: Option<u32>, index: u32) -> Place {
    match variant {
        Some(v) => base.with(Proj::VariantField(v, index)),
        None => base.with(Proj::Field(index)),
    }
}

fn field_tys(adt: &AdtDef, targs: &[Ty], variant: Option<u32>) -> Vec<Ty> {
    adt.fields(variant).iter().map(|f| f.ty.subst(targs)).collect()
}

pub fn build(kind: Glue, ty: &Ty, env: &Env, lang: &GlueLang) -> Body {
    let name = format!("{kind:?} glue for {}", env.display(ty, &[]));
    let r = Ty::reference(ty.clone(), false);
    let string_ref = Ty::reference(Ty::Adt(lang.string, Vec::new()), true);
    let (g, argc) = match kind {
        Glue::Eq => (eq(ty, env, lang, G::new(vec![r.clone(), r], Ty::Bool)), 2),
        Glue::Hash => (hash(ty, env, lang, G::new(vec![r, Ty::U64], Ty::U64)), 2),
        Glue::Fmt => (fmt(ty, env, lang, G::new(vec![r, string_ref], Ty::Unit), false), 2),
        Glue::Debug => (fmt(ty, env, lang, G::new(vec![r, string_ref], Ty::Unit), true), 2),
        Glue::Cmp => (
            cmp(
                ty,
                env,
                lang,
                G::new(vec![r.clone(), r.clone()], Ty::Adt(lang.ordering, Vec::new())),
            ),
            2,
        ),
        Glue::PartialCmp => (partial_cmp(ty, env, lang, G::new(vec![r.clone(), r], DISCR_TY)), 2),
        Glue::Clone => (clone(ty, env, G::new(vec![r], ty.clone())), 1),
        Glue::Drop => (drop(ty, env, G::new(vec![Ty::reference(ty.clone(), true)], Ty::Unit)), 1),
    };
    g.finish(name, argc)
}

pub fn build_ctor(adt: DefId, targs: &[Ty], variant: Option<u32>, env: &Env) -> Body {
    let ty = Ty::Adt(adt, targs.to_vec());
    let params = env.adt(adt).map(|a| field_tys(a, targs, variant)).unwrap_or_default();
    let n = params.len() as u32;
    let mut g = G::new(params, ty.clone());
    let fields = (1..=n).map(|l| Operand::Move(Place::local(l))).collect();
    g.set(RETURN, Rvalue::Aggregate { ty, variant, fields });
    g.term(Term::Return);
    g.finish("constructor".to_string(), n)
}

/// The C entry of a function or variant constructor (see `Instance::CEntry`): it takes the
/// same parameters and gives the same result, and the code generator lets it receive them as
/// C passes them. Its body calls the function the Ebe way.
pub fn build_c_entry(inner: &Instance, env: &Env, lang: &GlueLang) -> Result<Body, String> {
    let mut body = match inner {
        Instance::Ctor(adt, targs, variant) => build_ctor(*adt, targs, *variant, env),
        Instance::Fn(id, targs) => {
            let (params, ret) = inner.signature(env, lang);
            let n = params.len() as u32;
            let mut g = G::new(params, ret);
            let args = (1..=n).map(|l| Operand::Move(Place::local(l))).collect();
            g.call_into(Callee::Fn(*id, targs.clone()), args, Place::local(RETURN));
            g.term(Term::Return);
            let name = env.fn_sig(*id).map_or("function", |s| s.name.as_str());
            g.finish(format!("C entry of {name}"), n)
        }
        _ => return Err(format!("internal error: a C entry of `{inner:?}`")),
    };
    body.c_abi = true;
    Ok(body)
}

/// The entry point, C's `main(argc, argv)`: calls the user's `main`, handing it the
/// command-line arguments if it asks for them, and turns its result into an exit code.
pub fn build_main(main: DefId, env: &Env, lang: &GlueLang) -> Body {
    build_main_with(main, env, lang, false)
}

/// The entry point, as [build_main] makes it; in a hot build it first starts what loads the
/// patches `ebe watch --hot` sends (`core::hot::start`).
pub fn build_main_with(main: DefId, env: &Env, lang: &GlueLang, hot: bool) -> Body {
    let (argc, argv) = (Ty::Int(IntTy::I32), Ty::ptr(Ty::ptr(Ty::U8)));
    let mut g = G::new(vec![argc, argv], Ty::Int(IntTy::I32));
    if let Some(started) = lang.main_started {
        g.call(Callee::Fn(started, Vec::new()), Vec::new(), Ty::Unit);
    }
    if let (true, Some(init)) = (lang.trace, lang.trace_init) {
        g.call(Callee::Fn(init, Vec::new()), Vec::new(), Ty::Unit);
    }
    if let (true, Some(start)) = (hot, lang.hot_start) {
        g.call(Callee::Fn(start, Vec::new()), Vec::new(), Ty::Unit);
    }
    let sig = env.fn_sig(main);
    let ret = sig.map_or(Ty::Unit, |s| s.ret.clone());
    let mut main_args = Vec::new();
    if let Some((_, args_ty)) = sig.and_then(|s| s.params.first()) {
        let collected = g.call(
            Callee::Fn(lang.collect_args, Vec::new()),
            vec![copy(1), copy(2)],
            args_ty.clone(),
        );
        main_args.push(Operand::Move(Place::local(collected)));
    }
    let is_exit_code = |ty: &Ty| matches!(ty, Ty::Adt(id, _) if Some(*id) == lang.exit_code);
    match &ret {
        Ty::Adt(_, args) if args.len() == 2 => {
            let result = g.call(Callee::Fn(main, Vec::new()), main_args, ret.clone());
            let report = match lang.report_exit_result {
                Some(report) if is_exit_code(&args[0]) => report,
                _ => lang.report_main,
            };
            g.call_into(
                Callee::Fn(report, vec![args[1].clone()]),
                vec![Operand::Move(Place::local(result))],
                Place::local(RETURN),
            );
        }
        ty if let (true, Some(report)) = (is_exit_code(ty), lang.report_exit_code) => {
            let code = g.call(Callee::Fn(main, Vec::new()), main_args, ret.clone());
            g.call_into(
                Callee::Fn(report, Vec::new()),
                vec![Operand::Move(Place::local(code))],
                Place::local(RETURN),
            );
        }
        _ => {
            g.call(Callee::Fn(main, Vec::new()), main_args, ret.clone());
            g.set(RETURN, Rvalue::Use(Operand::Const(Const::Int(0, Ty::Int(IntTy::I32)))));
        }
    }
    write_coverage(&mut g, lang);
    if let Some(returned) = lang.main_returned {
        g.call_into(Callee::Fn(returned, Vec::new()), vec![copy(RETURN)], Place::local(RETURN));
    }
    g.term(Term::Return);
    g.finish("main".to_string(), 2)
}

/// The entry point of a test executable: runs the test whose number is the first argument
/// and exits with 0 when it passed. `ebe test` starts the executable once per test, so a
/// panic in one test does not take the others down with it.
///
/// Every test runs between `core::testing::begin`, which makes its `Test` (passed to a test
/// that takes one), and `finish`, which runs its cleanups and gives the exit code.
pub fn build_test_main(tests: &[(DefId, String)], env: &Env, lang: &GlueLang) -> Body {
    let int = Ty::Int(IntTy::I32);
    let mut g = G::new(vec![int.clone(), Ty::ptr(Ty::ptr(Ty::U8))], int.clone());
    if let Some(started) = lang.main_started {
        g.call(Callee::Fn(started, Vec::new()), Vec::new(), Ty::Unit);
    }
    if let (true, Some(init)) = (lang.trace, lang.trace_init) {
        g.call(Callee::Fn(init, Vec::new()), Vec::new(), Ty::Unit);
    }
    let index =
        g.call(Callee::Fn(lang.test_index, Vec::new()), vec![copy(1), copy(2)], int.clone());
    let dispatch = g.cur;
    let mut cases = Vec::new();
    let testing = match (lang.test_type, lang.test_begin, lang.test_finish, lang.test_finish_result)
    {
        (Some(ty), Some(begin), Some(finish), Some(finish_result)) => {
            Some((ty, begin, finish, finish_result))
        }
        _ => None,
    };
    for (i, (test, name)) in tests.iter().enumerate() {
        let block = g.block();
        cases.push((i as u64, block));
        g.start(block);
        let sig = env.fn_sig(*test);
        let ret = sig.map_or(Ty::Unit, |s| s.ret.clone());
        let error = match &ret {
            Ty::Adt(_, args) if args.len() == 2 => Some(args[1].clone()),
            _ => None,
        };
        if let Some((test_ty, begin, finish, finish_result)) = testing {
            let t_ty = Ty::Adt(test_ty, Vec::new());
            let name = Operand::Const(Const::Str(name.clone()));
            let t =
                g.call(Callee::Fn(begin, Vec::new()), vec![name, copy(1), copy(2)], t_ty.clone());
            let mut args = Vec::new();
            if sig.is_some_and(|s| !s.params.is_empty()) {
                let r = g.local(Ty::reference(t_ty, true));
                g.set(r, Rvalue::Ref(Place::local(t)));
                args.push(copy(r));
            }
            let result = g.call(Callee::Fn(*test, Vec::new()), args, ret.clone());
            let (end, end_args) = match error {
                Some(e) => (
                    Callee::Fn(finish_result, vec![e]),
                    vec![Operand::Move(Place::local(t)), Operand::Move(Place::local(result))],
                ),
                None => (Callee::Fn(finish, Vec::new()), vec![Operand::Move(Place::local(t))]),
            };
            g.call_into(end, end_args, Place::local(RETURN));
        } else if let Some(e) = error {
            let result = g.call(Callee::Fn(*test, Vec::new()), Vec::new(), ret.clone());
            g.call_into(
                Callee::Fn(lang.report_main, vec![e]),
                vec![Operand::Move(Place::local(result))],
                Place::local(RETURN),
            );
        } else {
            g.call(Callee::Fn(*test, Vec::new()), Vec::new(), ret.clone());
            g.set(RETURN, Rvalue::Use(Operand::Const(Const::Int(0, int.clone()))));
        }
        write_coverage(&mut g, lang);
        g.term(Term::Return);
    }
    let unknown = g.block();
    g.start(unknown);
    g.set(RETURN, Rvalue::Use(Operand::Const(Const::Int(2, int))));
    g.term(Term::Return);
    g.start(dispatch);
    g.term(Term::Switch { value: copy(index), cases, default: unknown });
    g.finish("test main".to_string(), 2)
}

/// Hand what the functions built with coverage or tracing recorded to the runtime, which writes it out.
fn write_coverage(g: &mut G, lang: &GlueLang) {
    if let (true, Some(write)) = (lang.coverage, lang.coverage_write) {
        g.call(Callee::Fn(write, Vec::new()), Vec::new(), Ty::Unit);
    }
    if let (true, Some(write)) = (lang.trace, lang.trace_write) {
        g.call(Callee::Fn(write, Vec::new()), Vec::new(), Ty::Unit);
    }
}

fn konst_bool(g: &mut G, value: bool) {
    g.set(RETURN, Rvalue::Use(Operand::Const(Const::Bool(value))));
}

/// View an array behind a reference local as a `[T]` local.
fn array_slice(g: &mut G, arr_ref: LocalIdx, elem: &Ty, n: u64) -> LocalIdx {
    let ptr = g.local(Ty::ptr(elem.clone()));
    let from = g.locals[arr_ref as usize].ty.clone();
    g.set(ptr, Rvalue::Cast(copy(arr_ref), from, Ty::ptr(elem.clone())));
    let slice = g.local(Ty::Slice(Box::new(elem.clone()), false));
    g.set(
        slice,
        Rvalue::MakeSlice { ptr: copy(ptr), len: Operand::Const(Const::Int(n as i128, Ty::USIZE)) },
    );
    slice
}

// --- equality -------------------------------------------------------------------------------

fn eq(ty: &Ty, env: &Env, lang: &GlueLang, mut g: G) -> G {
    let (a, b) = (1, 2);
    match ty {
        Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Ptr(_) | Ty::FnPtr(..) => {
            g.set(
                RETURN,
                Rvalue::BinOp(BinOp::Eq, Operand::Copy(deref(a)), Operand::Copy(deref(b))),
            );
        }
        Ty::Str => g.call_into(
            Callee::Fn(lang.str_eq, Vec::new()),
            vec![Operand::Copy(deref(a)), Operand::Copy(deref(b))],
            Place::local(RETURN),
        ),
        Ty::Slice(elem, _) => g.call_into(
            Callee::Fn(lang.slice_eq, vec![(**elem).clone()]),
            vec![Operand::Copy(deref(a)), Operand::Copy(deref(b))],
            Place::local(RETURN),
        ),
        Ty::Array(elem, n) => {
            let sa = array_slice(&mut g, a, elem, *n);
            let sb = array_slice(&mut g, b, elem, *n);
            g.call_into(
                Callee::Fn(lang.slice_eq, vec![(**elem).clone()]),
                vec![copy(sa), copy(sb)],
                Place::local(RETURN),
            );
        }
        Ty::Ref(inner, _) => g.call_into(
            Callee::Glue(Glue::Eq, (**inner).clone()),
            vec![Operand::Copy(deref(a)), Operand::Copy(deref(b))],
            Place::local(RETURN),
        ),
        Ty::Adt(id, targs) => {
            let Some(adt) = env.adt(*id) else {
                konst_bool(&mut g, true);
                g.term(Term::Return);
                return g;
            };
            if let Some(m) = adt.hooks.eq {
                g.call_into(
                    Callee::Fn(m, targs.clone()),
                    vec![copy(a), copy(b)],
                    Place::local(RETURN),
                );
                g.term(Term::Return);
                return g;
            }
            let no = g.block();
            let yes = g.block();
            let compare_fields = |g: &mut G, variant: Option<u32>| {
                for (i, fty) in field_tys(adt, targs, variant).into_iter().enumerate() {
                    let ra = g.ref_to(field_place(&deref(a), variant, i as u32), fty.clone());
                    let rb = g.ref_to(field_place(&deref(b), variant, i as u32), fty.clone());
                    let c = g.call(Callee::Glue(Glue::Eq, fty), vec![ra, rb], Ty::Bool);
                    let next = g.block();
                    g.term(Term::Switch { value: copy(c), cases: vec![(0, no)], default: next });
                    g.start(next);
                }
                g.goto(yes);
            };
            match &adt.kind {
                AdtKind::Struct(_) => compare_fields(&mut g, None),
                AdtKind::Enum(variants) => {
                    let da = g.local(DISCR_TY);
                    g.set(da, Rvalue::Discriminant(deref(a)));
                    let db = g.local(DISCR_TY);
                    g.set(db, Rvalue::Discriminant(deref(b)));
                    let same = g.local(Ty::Bool);
                    g.set(same, Rvalue::BinOp(BinOp::Eq, copy(da), copy(db)));
                    let dispatch = g.block();
                    g.term(Term::Switch {
                        value: copy(same),
                        cases: vec![(0, no)],
                        default: dispatch,
                    });
                    let mut cases = Vec::new();
                    for (v, variant) in variants.iter().enumerate() {
                        if variant.fields.is_empty() {
                            continue;
                        }
                        let block = g.block();
                        cases.push((v as u64, block));
                        g.start(block);
                        compare_fields(&mut g, Some(v as u32));
                    }
                    g.start(dispatch);
                    g.term(Term::Switch { value: copy(da), cases, default: yes });
                }
            }
            g.start(no);
            konst_bool(&mut g, false);
            g.term(Term::Return);
            g.start(yes);
            konst_bool(&mut g, true);
        }
        _ => konst_bool(&mut g, true),
    }
    g.term(Term::Return);
    g
}

// --- ordering -------------------------------------------------------------------------------

/// The variants of `Ordering`, by their number.
const LESS: u32 = 0;
const EQUAL: u32 = 1;
const GREATER: u32 = 2;
/// What [Glue::PartialCmp] returns besides them.
const UNORDERED: u32 = 3;

/// `Ordering::Less`, `Equal` or `Greater` into RETURN.
fn set_ordering(g: &mut G, ordering: DefId, variant: u32) {
    g.set(
        RETURN,
        Rvalue::Aggregate {
            ty: Ty::Adt(ordering, Vec::new()),
            variant: Some(variant),
            fields: Vec::new(),
        },
    );
}

/// Return `Less`, `Equal` or `Greater` by comparing two scalars with `<` and `>`.
fn order_scalars(g: &mut G, ordering: DefId, x: Operand, y: Operand) {
    compare_scalars(g, x, y, |g, variant| set_ordering(g, ordering, variant));
}

/// Store with `set` which variant of `Ordering` two scalars give, and return.
fn compare_scalars(g: &mut G, x: Operand, y: Operand, set: impl Fn(&mut G, u32)) {
    let konst = |g: &mut G, v: u32| {
        set(g, v);
        g.term(Term::Return);
    };
    let below = g.local(Ty::Bool);
    g.set(below, Rvalue::BinOp(BinOp::Lt, x.clone(), y.clone()));
    let (less, not_less) = (g.block(), g.block());
    g.term(Term::Switch { value: copy(below), cases: vec![(0, not_less)], default: less });
    g.start(less);
    konst(g, LESS);
    g.start(not_less);
    let above = g.local(Ty::Bool);
    g.set(above, Rvalue::BinOp(BinOp::Gt, x, y));
    let (greater, equal) = (g.block(), g.block());
    g.term(Term::Switch { value: copy(above), cases: vec![(0, equal)], default: greater });
    g.start(greater);
    konst(g, GREATER);
    g.start(equal);
    konst(g, EQUAL);
}

/// Map an IEEE-754 float to a signed integer key whose signed order is `totalOrder`
/// (`-NaN < -inf < -0.0 < +0.0 < +inf < +NaN`).
fn float_total_key(g: &mut G, f: FloatTy, place: Place) -> LocalIdx {
    let (signed, unsigned, shift) = match f {
        FloatTy::F32 => (Ty::Int(IntTy::I32), Ty::Int(IntTy::U32), 31i128),
        FloatTy::F64 => (Ty::Int(IntTy::I64), Ty::U64, 63i128),
    };
    let bits = g.local(signed.clone());
    g.set(bits, Rvalue::Use(Operand::Copy(place)));
    let sign = g.local(signed.clone());
    g.set(
        sign,
        Rvalue::BinOp(BinOp::Shr, copy(bits), Operand::Const(Const::Int(shift, signed.clone()))),
    );
    let sign_u = g.local(unsigned.clone());
    g.set(sign_u, Rvalue::Cast(copy(sign), signed.clone(), unsigned.clone()));
    let mask_u = g.local(unsigned.clone());
    g.set(
        mask_u,
        Rvalue::BinOp(BinOp::Shr, copy(sign_u), Operand::Const(Const::Int(1, unsigned.clone()))),
    );
    let mask = g.local(signed.clone());
    g.set(mask, Rvalue::Cast(copy(mask_u), unsigned, signed.clone()));
    let key = g.local(signed);
    g.set(key, Rvalue::BinOp(BinOp::BitXor, copy(bits), copy(mask)));
    key
}

/// Structural ordering: fields in the order they are declared, the first difference
/// decides; variants of an enum in the order they are declared.
fn cmp(ty: &Ty, env: &Env, lang: &GlueLang, mut g: G) -> G {
    let (a, b) = (1, 2);
    let ordering = lang.ordering;
    let ordering_ty = Ty::Adt(ordering, Vec::new());
    let equal = |g: &mut G| set_ordering(g, ordering, EQUAL);
    match ty {
        Ty::Int(_) | Ty::Bool | Ty::Char | Ty::Ptr(_) | Ty::FnPtr(..) => {
            order_scalars(&mut g, ordering, Operand::Copy(deref(a)), Operand::Copy(deref(b)));
            return g;
        }
        Ty::Float(f) => {
            let ka = float_total_key(&mut g, *f, deref(a));
            let kb = float_total_key(&mut g, *f, deref(b));
            order_scalars(&mut g, ordering, copy(ka), copy(kb));
            return g;
        }
        Ty::Str => g.call_into(
            Callee::Fn(lang.str_cmp, Vec::new()),
            vec![Operand::Copy(deref(a)), Operand::Copy(deref(b))],
            Place::local(RETURN),
        ),
        Ty::Slice(elem, _) => g.call_into(
            Callee::Fn(lang.slice_cmp, vec![(**elem).clone()]),
            vec![Operand::Copy(deref(a)), Operand::Copy(deref(b))],
            Place::local(RETURN),
        ),
        Ty::Array(elem, n) => {
            let sa = array_slice(&mut g, a, elem, *n);
            let sb = array_slice(&mut g, b, elem, *n);
            g.call_into(
                Callee::Fn(lang.slice_cmp, vec![(**elem).clone()]),
                vec![copy(sa), copy(sb)],
                Place::local(RETURN),
            );
        }
        Ty::Ref(inner, _) => g.call_into(
            Callee::Glue(Glue::Cmp, (**inner).clone()),
            vec![Operand::Copy(deref(a)), Operand::Copy(deref(b))],
            Place::local(RETURN),
        ),
        Ty::Adt(id, targs) => {
            let Some(adt) = env.adt(*id) else {
                equal(&mut g);
                g.term(Term::Return);
                return g;
            };
            if let Some(m) = adt.hooks.cmp {
                g.call_into(
                    Callee::Fn(m, targs.clone()),
                    vec![copy(a), copy(b)],
                    Place::local(RETURN),
                );
                g.term(Term::Return);
                return g;
            }
            // the result is in RETURN whenever control reaches `done`
            let done = g.block();
            let compare_fields = |g: &mut G, variant: Option<u32>| {
                for (i, fty) in field_tys(adt, targs, variant).into_iter().enumerate() {
                    let ra = g.ref_to(field_place(&deref(a), variant, i as u32), fty.clone());
                    let rb = g.ref_to(field_place(&deref(b), variant, i as u32), fty.clone());
                    let c = g.call(Callee::Glue(Glue::Cmp, fty), vec![ra, rb], ordering_ty.clone());
                    g.set(RETURN, Rvalue::Use(copy(c)));
                    // equal fields: on to the next one
                    let which = g.local(DISCR_TY);
                    g.set(which, Rvalue::Discriminant(Place::local(c)));
                    let next = g.block();
                    g.term(Term::Switch {
                        value: copy(which),
                        cases: vec![(EQUAL as u64, next)],
                        default: done,
                    });
                    g.start(next);
                }
                set_ordering(g, ordering, EQUAL);
                g.goto(done);
            };
            match &adt.kind {
                AdtKind::Struct(_) => compare_fields(&mut g, None),
                AdtKind::Enum(variants) => {
                    let da = g.local(DISCR_TY);
                    g.set(da, Rvalue::Discriminant(deref(a)));
                    let db = g.local(DISCR_TY);
                    g.set(db, Rvalue::Discriminant(deref(b)));
                    let same = g.local(Ty::Bool);
                    g.set(same, Rvalue::BinOp(BinOp::Eq, copy(da), copy(db)));
                    let (differ, dispatch) = (g.block(), g.block());
                    g.term(Term::Switch {
                        value: copy(same),
                        cases: vec![(0, differ)],
                        default: dispatch,
                    });
                    g.start(differ);
                    order_scalars(&mut g, ordering, copy(da), copy(db));
                    let mut cases = Vec::new();
                    for (v, variant) in variants.iter().enumerate() {
                        if variant.fields.is_empty() {
                            continue;
                        }
                        let block = g.block();
                        cases.push((v as u64, block));
                        g.start(block);
                        compare_fields(&mut g, Some(v as u32));
                    }
                    let same_variant = g.block();
                    g.start(same_variant);
                    equal(&mut g);
                    g.goto(done);
                    g.start(dispatch);
                    g.term(Term::Switch { value: copy(da), cases, default: same_variant });
                }
            }
            g.start(done);
        }
        _ => equal(&mut g),
    }
    g.term(Term::Return);
    g
}

// --- relational operators -------------------------------------------------------------------

/// Whether two values of type `ty` can have no order: it holds a float where the derived
/// comparison looks. What an `Ord` impl decides is total, except for the impls of `core`
/// that compare what a value holds. Only for types that are known.
pub(crate) fn may_be_unordered(ty: &Ty, env: &Env) -> bool {
    fn walk(ty: &Ty, env: &Env, seen: &mut Vec<Ty>) -> bool {
        match ty {
            Ty::Float(_) => true,
            Ty::Ref(inner, _) | Ty::Array(inner, _) | Ty::Slice(inner, _) => walk(inner, env, seen),
            Ty::Opaque(_) => {
                let revealed = env.reveal(ty);
                *revealed != *ty && walk(&revealed, env, seen)
            }
            Ty::Adt(id, targs) => {
                // a type that holds itself adds nothing the second time, and one that does
                // so with a larger argument each time is left to the instantiation limit
                if seen.contains(ty) || ty.depth() > crate::mono::MAX_TYPE_DEPTH || seen.len() > 256
                {
                    return false;
                }
                seen.push(ty.clone());
                let Some(adt) = env.adt(*id) else { return false };
                if adt.hooks.cmp.is_some() {
                    let holds = ["Vec", "Box", "Reverse"]
                        .iter()
                        .any(|name| env.core_type(name) == Some(*id));
                    return holds && targs.iter().any(|t| walk(t, env, seen));
                }
                let variants: Vec<Option<u32>> = match &adt.kind {
                    AdtKind::Struct(_) => vec![None],
                    AdtKind::Enum(variants) => (0..variants.len() as u32).map(Some).collect(),
                };
                variants
                    .into_iter()
                    .any(|v| field_tys(adt, targs, v).iter().any(|t| walk(t, env, seen)))
            }
            _ => false,
        }
    }
    walk(ty, env, &mut Vec::new())
}

/// The number of the variant two values of type `ty` give, or [UNORDERED]. `ra` and `rb`
/// are references to them.
fn part(g: &mut G, ty: &Ty, env: &Env, lang: &GlueLang, ra: Operand, rb: Operand) -> LocalIdx {
    if may_be_unordered(ty, env) {
        return g.call(Callee::Glue(Glue::PartialCmp, ty.clone()), vec![ra, rb], DISCR_TY);
    }
    let order = g.call(
        Callee::Glue(Glue::Cmp, ty.clone()),
        vec![ra, rb],
        Ty::Adt(lang.ordering, Vec::new()),
    );
    let which = g.local(DISCR_TY);
    g.set(which, Rvalue::Discriminant(Place::local(order)));
    which
}

fn set_code(g: &mut G, code: u32) {
    g.set(RETURN, Rvalue::Use(Operand::Const(Const::Int(code as i128, DISCR_TY))));
}

/// Return what `which` says unless it says `Equal`, and go on in a new block otherwise.
fn unless_equal(g: &mut G, which: LocalIdx, done: BlockIdx) {
    g.set(RETURN, Rvalue::Use(copy(which)));
    let next = g.block();
    g.term(Term::Switch { value: copy(which), cases: vec![(EQUAL as u64, next)], default: done });
    g.start(next);
}

/// Element by element, then by length, as `core::slice_cmp` does.
fn partial_slices(
    g: &mut G,
    elem: &Ty,
    env: &Env,
    lang: &GlueLang,
    sa: LocalIdx,
    sb: LocalIdx,
    done: BlockIdx,
) {
    let (na, nb, i) = (g.local(Ty::USIZE), g.local(Ty::USIZE), g.local(Ty::USIZE));
    g.set(na, Rvalue::Len(Place::local(sa)));
    g.set(nb, Rvalue::Len(Place::local(sb)));
    g.set(i, Rvalue::Use(Operand::Const(Const::Int(0, Ty::USIZE))));
    let (head, second, body, lengths) = (g.block(), g.block(), g.block(), g.block());
    g.goto(head);
    for (block, len, next) in [(head, na, second), (second, nb, body)] {
        g.start(block);
        let within = g.local(Ty::Bool);
        g.set(within, Rvalue::BinOp(BinOp::Lt, copy(i), copy(len)));
        g.term(Term::Switch { value: copy(within), cases: vec![(0, lengths)], default: next });
    }
    g.start(body);
    let ra = g.ref_to(Place::local(sa).with(Proj::Index(i)), elem.clone());
    let rb = g.ref_to(Place::local(sb).with(Proj::Index(i)), elem.clone());
    let which = part(g, elem, env, lang, ra, rb);
    unless_equal(g, which, done);
    g.set(
        i,
        Rvalue::wrapping(
            IntOp::WrappingAdd,
            Ty::USIZE,
            copy(i),
            Operand::Const(Const::Int(1, Ty::USIZE)),
        ),
    );
    g.goto(head);
    g.start(lengths);
    compare_scalars(g, copy(na), copy(nb), set_code);
}

/// The structural ordering of [cmp], with floats compared so that a NaN has no order. Values
/// that hold no NaN order as they do there, `-0.0` before `0.0` included.
fn partial_cmp(ty: &Ty, env: &Env, lang: &GlueLang, mut g: G) -> G {
    let (a, b) = (1, 2);
    // the result is in RETURN whenever control reaches `done`
    let done = g.block();
    g.blocks[done as usize].term = Term::Return;
    match ty {
        Ty::Float(f) => {
            let nan_a = g.local(Ty::Bool);
            g.set(
                nan_a,
                Rvalue::BinOp(BinOp::Ne, Operand::Copy(deref(a)), Operand::Copy(deref(a))),
            );
            let nan_b = g.local(Ty::Bool);
            g.set(
                nan_b,
                Rvalue::BinOp(BinOp::Ne, Operand::Copy(deref(b)), Operand::Copy(deref(b))),
            );
            let nan = g.local(Ty::Bool);
            g.set(nan, Rvalue::BinOp(BinOp::BitOr, copy(nan_a), copy(nan_b)));
            let (unordered, ordered) = (g.block(), g.block());
            g.term(Term::Switch {
                value: copy(nan),
                cases: vec![(0, ordered)],
                default: unordered,
            });
            g.start(unordered);
            set_code(&mut g, UNORDERED);
            g.goto(done);
            g.start(ordered);
            let ka = float_total_key(&mut g, *f, deref(a));
            let kb = float_total_key(&mut g, *f, deref(b));
            compare_scalars(&mut g, copy(ka), copy(kb), set_code);
        }
        Ty::Slice(elem, _) => {
            let (sa, sb) = (g.local(ty.clone()), g.local(ty.clone()));
            g.set(sa, Rvalue::Use(Operand::Copy(deref(a))));
            g.set(sb, Rvalue::Use(Operand::Copy(deref(b))));
            partial_slices(&mut g, elem, env, lang, sa, sb, done);
        }
        Ty::Array(elem, n) => {
            let sa = array_slice(&mut g, a, elem, *n);
            let sb = array_slice(&mut g, b, elem, *n);
            partial_slices(&mut g, elem, env, lang, sa, sb, done);
        }
        Ty::Ref(inner, _) => {
            let (ra, rb) = (Operand::Copy(deref(a)), Operand::Copy(deref(b)));
            let which = part(&mut g, inner, env, lang, ra, rb);
            g.set(RETURN, Rvalue::Use(copy(which)));
            g.goto(done);
        }
        // `Vec`, `Box` and `Reverse` compare what they hold, which their `cmp` does totally
        Ty::Adt(id, targs) if *id == lang.vec => {
            let elem = targs[0].clone();
            let slices = [a, b].map(|side| {
                let slice = g.local(Ty::Slice(Box::new(elem.clone()), false));
                let ptr = Operand::Copy(field_place(&deref(side), None, 0));
                let len = Operand::Copy(field_place(&deref(side), None, 1));
                g.set(slice, Rvalue::MakeSlice { ptr, len });
                slice
            });
            partial_slices(&mut g, &elem, env, lang, slices[0], slices[1], done);
        }
        Ty::Adt(id, targs) if *id == lang.boxed => {
            let held = targs[0].clone();
            let [ra, rb] = [a, b].map(|side| {
                let ptr = g.local(Ty::ptr(held.clone()));
                g.set(ptr, Rvalue::Use(Operand::Copy(field_place(&deref(side), None, 0))));
                g.ref_to(deref(ptr), held.clone())
            });
            let which = part(&mut g, &held, env, lang, ra, rb);
            g.set(RETURN, Rvalue::Use(copy(which)));
            g.goto(done);
        }
        Ty::Adt(id, targs) if *id == lang.reverse => {
            let held = targs[0].clone();
            let rb = g.ref_to(field_place(&deref(b), None, 0), held.clone());
            let ra = g.ref_to(field_place(&deref(a), None, 0), held.clone());
            let which = part(&mut g, &held, env, lang, rb, ra);
            g.set(RETURN, Rvalue::Use(copy(which)));
            g.goto(done);
        }
        Ty::Adt(id, targs) if env.adt(*id).is_some_and(|adt| adt.hooks.cmp.is_none()) => {
            let adt = env.adt(*id).expect("checked by the guard");
            let compare_fields = |g: &mut G, variant: Option<u32>| {
                for (i, fty) in field_tys(adt, targs, variant).into_iter().enumerate() {
                    let ra = g.ref_to(field_place(&deref(a), variant, i as u32), fty.clone());
                    let rb = g.ref_to(field_place(&deref(b), variant, i as u32), fty.clone());
                    let which = part(g, &fty, env, lang, ra, rb);
                    unless_equal(g, which, done);
                }
                set_code(g, EQUAL);
                g.goto(done);
            };
            match &adt.kind {
                AdtKind::Struct(_) => compare_fields(&mut g, None),
                AdtKind::Enum(variants) => {
                    let da = g.local(DISCR_TY);
                    g.set(da, Rvalue::Discriminant(deref(a)));
                    let db = g.local(DISCR_TY);
                    g.set(db, Rvalue::Discriminant(deref(b)));
                    let same = g.local(Ty::Bool);
                    g.set(same, Rvalue::BinOp(BinOp::Eq, copy(da), copy(db)));
                    let (differ, dispatch) = (g.block(), g.block());
                    g.term(Term::Switch {
                        value: copy(same),
                        cases: vec![(0, differ)],
                        default: dispatch,
                    });
                    g.start(differ);
                    compare_scalars(&mut g, copy(da), copy(db), set_code);
                    let mut cases = Vec::new();
                    for (v, variant) in variants.iter().enumerate() {
                        if variant.fields.is_empty() {
                            continue;
                        }
                        let block = g.block();
                        cases.push((v as u64, block));
                        g.start(block);
                        compare_fields(&mut g, Some(v as u32));
                    }
                    let same_variant = g.block();
                    g.start(same_variant);
                    set_code(&mut g, EQUAL);
                    g.goto(done);
                    g.start(dispatch);
                    g.term(Term::Switch { value: copy(da), cases, default: same_variant });
                }
            }
        }
        // a type with a total order: what `cmp` returns
        _ => {
            let ordering = Ty::Adt(lang.ordering, Vec::new());
            let args = vec![copy(a), copy(b)];
            let order = g.call(Callee::Glue(Glue::Cmp, ty.clone()), args, ordering);
            g.set(RETURN, Rvalue::Discriminant(Place::local(order)));
            g.goto(done);
        }
    }
    g
}

// --- hashing --------------------------------------------------------------------------------

fn hash(ty: &Ty, env: &Env, lang: &GlueLang, mut g: G) -> G {
    let (a, state) = (1, 2);
    let mix = |g: &mut G, state: LocalIdx, value: Operand| -> LocalIdx {
        g.call(Callee::Fn(lang.hash_mix, Vec::new()), vec![copy(state), value], Ty::U64)
    };
    match ty {
        Ty::Int(_) | Ty::Bool | Ty::Char | Ty::Ptr(_) | Ty::FnPtr(..) => {
            let v = g.local(Ty::U64);
            g.set(v, Rvalue::Cast(Operand::Copy(deref(a)), ty.clone(), Ty::U64));
            let h = mix(&mut g, state, copy(v));
            g.set(RETURN, Rvalue::Use(copy(h)));
        }
        Ty::Float(f) => {
            // Canonicalise -0.0 to +0.0 so equal zeroes hash alike (`-0.0 == +0.0`).
            let int = match f {
                FloatTy::F32 => Ty::Int(IntTy::U32),
                FloatTy::F64 => Ty::U64,
            };
            let is_zero = g.local(Ty::Bool);
            g.set(
                is_zero,
                Rvalue::BinOp(
                    BinOp::Eq,
                    Operand::Copy(deref(a)),
                    Operand::Const(Const::Float(0.0f64.to_bits(), Ty::Float(*f))),
                ),
            );
            let v = g.local(Ty::U64);
            let (zero_b, nonzero_b, done_b) = (g.block(), g.block(), g.block());
            g.term(Term::Switch {
                value: copy(is_zero),
                cases: vec![(0, nonzero_b)],
                default: zero_b,
            });
            g.start(zero_b);
            g.set(v, Rvalue::Use(Operand::Const(Const::Int(0, Ty::U64))));
            g.goto(done_b);
            g.start(nonzero_b);
            let bits = g.local(int.clone());
            g.set(bits, Rvalue::Use(Operand::Copy(deref(a))));
            g.set(v, Rvalue::Cast(copy(bits), int, Ty::U64));
            g.goto(done_b);
            g.start(done_b);
            let h = mix(&mut g, state, copy(v));
            g.set(RETURN, Rvalue::Use(copy(h)));
        }
        Ty::Str => g.call_into(
            Callee::Fn(lang.hash_str, Vec::new()),
            vec![copy(state), Operand::Copy(deref(a))],
            Place::local(RETURN),
        ),
        Ty::Slice(elem, _) => g.call_into(
            Callee::Fn(lang.slice_hash, vec![(**elem).clone()]),
            vec![Operand::Copy(deref(a)), copy(state)],
            Place::local(RETURN),
        ),
        Ty::Array(elem, n) => {
            let s = array_slice(&mut g, a, elem, *n);
            g.call_into(
                Callee::Fn(lang.slice_hash, vec![(**elem).clone()]),
                vec![copy(s), copy(state)],
                Place::local(RETURN),
            );
        }
        Ty::Ref(inner, _) => g.call_into(
            Callee::Glue(Glue::Hash, (**inner).clone()),
            vec![Operand::Copy(deref(a)), copy(state)],
            Place::local(RETURN),
        ),
        Ty::Adt(id, targs) => {
            let Some(adt) = env.adt(*id) else {
                g.set(RETURN, Rvalue::Use(copy(state)));
                g.term(Term::Return);
                return g;
            };
            if let Some(m) = adt.hooks.hash {
                g.call_into(
                    Callee::Fn(m, targs.clone()),
                    vec![copy(a), copy(state)],
                    Place::local(RETURN),
                );
                g.term(Term::Return);
                return g;
            }
            // the running state lives in the return slot
            g.set(RETURN, Rvalue::Use(copy(state)));
            let hash_fields = |g: &mut G, variant: Option<u32>| {
                for (i, fty) in field_tys(adt, targs, variant).into_iter().enumerate() {
                    let r = g.ref_to(field_place(&deref(a), variant, i as u32), fty.clone());
                    g.call_into(
                        Callee::Glue(Glue::Hash, fty),
                        vec![r, copy(RETURN)],
                        Place::local(RETURN),
                    );
                }
            };
            match &adt.kind {
                AdtKind::Struct(_) => hash_fields(&mut g, None),
                AdtKind::Enum(variants) => {
                    let d = g.local(DISCR_TY);
                    g.set(d, Rvalue::Discriminant(deref(a)));
                    let wide = g.local(Ty::U64);
                    g.set(wide, Rvalue::Cast(copy(d), DISCR_TY, Ty::U64));
                    g.call_into(
                        Callee::Fn(lang.hash_mix, Vec::new()),
                        vec![copy(RETURN), copy(wide)],
                        Place::local(RETURN),
                    );
                    let dispatch = g.cur;
                    let done = g.block();
                    let mut cases = Vec::new();
                    for (v, variant) in variants.iter().enumerate() {
                        if variant.fields.is_empty() {
                            continue;
                        }
                        let block = g.block();
                        cases.push((v as u64, block));
                        g.start(block);
                        hash_fields(&mut g, Some(v as u32));
                        g.goto(done);
                    }
                    g.start(dispatch);
                    g.term(Term::Switch { value: copy(d), cases, default: done });
                    g.start(done);
                }
            }
        }
        _ => g.set(RETURN, Rvalue::Use(copy(state))),
    }
    g.term(Term::Return);
    g
}

// --- formatting -----------------------------------------------------------------------------

/// Write a value to a string as `{}` does, or as `{:?}` does when `debug` is set: then
/// strings and characters are quoted wherever they are in the value. A type of the core
/// library that formats itself says how it looks for debugging with a method `fmt_debug`;
/// other types that implement `Fmt` look the same either way.
fn fmt(ty: &Ty, env: &Env, lang: &GlueLang, mut g: G, debug: bool) -> G {
    let (a, w) = (1, 2);
    let glue = if debug { Glue::Debug } else { Glue::Fmt };
    let push = |g: &mut G, text: &str| {
        g.call(
            Callee::Fn(lang.push_str, Vec::new()),
            vec![copy(w), Operand::Const(Const::Str(text.to_string()))],
            Ty::Unit,
        );
    };
    let prim = |g: &mut G, f: DefId, wide: Ty| {
        let v = g.local(wide.clone());
        g.set(v, Rvalue::Cast(Operand::Copy(deref(a)), ty.clone(), wide));
        g.call(Callee::Fn(f, Vec::new()), vec![copy(w), copy(v)], Ty::Unit);
    };
    match ty {
        // a `dyn` value prints as the value it is: the table it carries says how
        Ty::Dyn(_) => {
            let writer = g.locals[w as usize].ty.clone();
            let fn_ty = Ty::FnPtr(vec![Ty::ptr(Ty::U8), writer], Box::new(Ty::Unit));
            let mut emit = |ty: Ty, rv: Rvalue| {
                let local = g.local(ty);
                g.set(local, rv);
                local
            };
            if let Some((function, data)) =
                crate::dynamic::callee(&copy(a), crate::dynamic::FMT_SLOT, fn_ty, &mut emit)
            {
                g.call(Callee::Ptr(function), vec![data, copy(w)], Ty::Unit);
            }
        }
        // a raw pointer to a `dyn` value prints as the address of the value
        Ty::Ptr(inner) if matches!(**inner, Ty::Dyn(_)) => {
            let byte_ptr = Ty::ptr(Ty::U8);
            let address = g.local(byte_ptr.clone());
            g.set(address, Rvalue::DataPtr(Operand::Copy(deref(a))));
            let v = g.local(Ty::USIZE);
            g.set(v, Rvalue::Cast(copy(address), byte_ptr, Ty::USIZE));
            g.call(Callee::Fn(lang.fmt_ptr, Vec::new()), vec![copy(w), copy(v)], Ty::Unit);
        }
        Ty::Int(i) if i.signed() => prim(&mut g, lang.fmt_int, Ty::I64),
        Ty::Int(_) => prim(&mut g, lang.fmt_uint, Ty::U64),
        Ty::Float(FloatTy::F32) => prim(&mut g, lang.fmt_float32, Ty::Float(FloatTy::F32)),
        Ty::Float(_) => prim(&mut g, lang.fmt_float, Ty::Float(FloatTy::F64)),
        Ty::Ptr(_) | Ty::FnPtr(..) => prim(&mut g, lang.fmt_ptr, Ty::USIZE),
        Ty::Bool => {
            g.call(
                Callee::Fn(lang.fmt_bool, Vec::new()),
                vec![copy(w), Operand::Copy(deref(a))],
                Ty::Unit,
            );
        }
        Ty::Char => {
            let f = if debug { lang.fmt_char_debug } else { lang.fmt_char };
            g.call(Callee::Fn(f, Vec::new()), vec![copy(w), Operand::Copy(deref(a))], Ty::Unit);
        }
        Ty::Str => {
            let f = if debug { lang.fmt_str_debug } else { lang.push_str };
            g.call(Callee::Fn(f, Vec::new()), vec![copy(w), Operand::Copy(deref(a))], Ty::Unit);
        }
        Ty::Unit => push(&mut g, "()"),
        Ty::Slice(elem, _) => {
            let f = if debug { lang.fmt_slice_debug } else { lang.fmt_slice };
            g.call(
                Callee::Fn(f, vec![(**elem).clone()]),
                vec![copy(w), Operand::Copy(deref(a))],
                Ty::Unit,
            );
        }
        Ty::Array(elem, n) => {
            let s = array_slice(&mut g, a, elem, *n);
            let f = if debug { lang.fmt_slice_debug } else { lang.fmt_slice };
            g.call(Callee::Fn(f, vec![(**elem).clone()]), vec![copy(w), copy(s)], Ty::Unit);
        }
        Ty::Ref(inner, _) => {
            g.call(
                Callee::Glue(glue, (**inner).clone()),
                vec![Operand::Copy(deref(a)), copy(w)],
                Ty::Unit,
            );
        }
        Ty::Adt(id, targs) => {
            let Some(adt) = env.adt(*id) else {
                g.term(Term::Return);
                return g;
            };
            let core_debug = env.method(*id, "fmt_debug").filter(|m| {
                env.fn_sig(*m)
                    .is_some_and(|sig| sig.package == "core" || sig.package.starts_with("core/"))
            });
            if debug && let Some(m) = core_debug {
                g.call(Callee::Fn(m, targs.clone()), vec![copy(a), copy(w)], Ty::Unit);
                g.term(Term::Return);
                return g;
            }
            if let Some(m) = adt.hooks.fmt {
                g.call(Callee::Fn(m, targs.clone()), vec![copy(a), copy(w)], Ty::Unit);
                g.term(Term::Return);
                return g;
            }
            let fmt_fields = |g: &mut G, variant: Option<u32>, name: &str, kind: VariantKind| {
                let tys = field_tys(adt, targs, variant);
                let names: Vec<String> =
                    adt.fields(variant).iter().map(|f| f.name.clone()).collect();
                let (open, close) = match kind {
                    VariantKind::Unit => (String::new(), ""),
                    VariantKind::Tuple => ("(".to_string(), ")"),
                    VariantKind::Record => (" { ".to_string(), " }"),
                };
                if tys.is_empty() {
                    push(g, name);
                    return;
                }
                let mut lead = format!("{name}{open}");
                for (i, fty) in tys.into_iter().enumerate() {
                    if kind == VariantKind::Record {
                        lead.push_str(&names[i]);
                        lead.push_str(": ");
                    }
                    push(g, &lead);
                    lead = ", ".to_string();
                    let r = g.ref_to(field_place(&deref(a), variant, i as u32), fty.clone());
                    g.call(Callee::Glue(glue, fty), vec![r, copy(w)], Ty::Unit);
                }
                push(g, close);
            };
            match &adt.kind {
                AdtKind::Struct(_) => {
                    let kind = if adt.tuple { VariantKind::Tuple } else { VariantKind::Record };
                    fmt_fields(&mut g, None, &adt.name, kind)
                }
                AdtKind::Enum(variants) => {
                    let d = g.local(DISCR_TY);
                    g.set(d, Rvalue::Discriminant(deref(a)));
                    let dispatch = g.cur;
                    let done = g.block();
                    let mut cases = Vec::new();
                    for (v, variant) in variants.iter().enumerate() {
                        let block = g.block();
                        cases.push((v as u64, block));
                        g.start(block);
                        fmt_fields(&mut g, Some(v as u32), &variant.name, variant.kind);
                        g.goto(done);
                    }
                    g.start(dispatch);
                    g.term(Term::Switch { value: copy(d), cases, default: done });
                    g.start(done);
                }
            }
        }
        _ => push(&mut g, "?"),
    }
    g.term(Term::Return);
    g
}

// --- cloning --------------------------------------------------------------------------------

fn clone(ty: &Ty, env: &Env, mut g: G) -> G {
    let a = 1;
    if env.is_copy(ty) {
        g.set(RETURN, Rvalue::Use(Operand::Copy(deref(a))));
        g.term(Term::Return);
        return g;
    }
    match ty {
        Ty::Adt(id, targs) => {
            let Some(adt) = env.adt(*id) else {
                g.term(Term::Return);
                return g;
            };
            if let Some(m) = env.clone_fn(adt) {
                g.call_into(Callee::Fn(m, targs.clone()), vec![copy(a)], Place::local(RETURN));
                g.term(Term::Return);
                return g;
            }
            let clone_fields = |g: &mut G, variant: Option<u32>| {
                let mut fields = Vec::new();
                for (i, fty) in field_tys(adt, targs, variant).into_iter().enumerate() {
                    let r = g.ref_to(field_place(&deref(a), variant, i as u32), fty.clone());
                    let c = g.call(Callee::Glue(Glue::Clone, fty.clone()), vec![r], fty);
                    fields.push(Operand::Move(Place::local(c)));
                }
                g.set(RETURN, Rvalue::Aggregate { ty: ty.clone(), variant, fields });
            };
            match &adt.kind {
                AdtKind::Struct(_) => clone_fields(&mut g, None),
                AdtKind::Enum(variants) => {
                    let d = g.local(DISCR_TY);
                    g.set(d, Rvalue::Discriminant(deref(a)));
                    let dispatch = g.cur;
                    let done = g.block();
                    let mut cases = Vec::new();
                    for v in 0..variants.len() {
                        let block = g.block();
                        cases.push((v as u64, block));
                        g.start(block);
                        clone_fields(&mut g, Some(v as u32));
                        g.goto(done);
                    }
                    g.start(dispatch);
                    g.term(Term::Switch { value: copy(d), cases, default: done });
                    g.start(done);
                }
            }
        }
        Ty::Array(elem, n) => {
            if *n > 0 {
                let idx = g.local(Ty::USIZE);
                g.set(idx, Rvalue::Use(Operand::Const(Const::Int(0, Ty::USIZE))));
                let (head, body_b, done) = (g.block(), g.block(), g.block());
                g.goto(head);
                g.start(head);
                let cond = g.local(Ty::Bool);
                g.set(
                    cond,
                    Rvalue::BinOp(
                        BinOp::Lt,
                        copy(idx),
                        Operand::Const(Const::Int(*n as i128, Ty::USIZE)),
                    ),
                );
                g.term(Term::Switch { value: copy(cond), cases: vec![(0, done)], default: body_b });
                g.start(body_b);
                let r = g.ref_to(deref(a).with(Proj::Index(idx)), (**elem).clone());
                g.call_into(
                    Callee::Glue(Glue::Clone, (**elem).clone()),
                    vec![r],
                    Place::local(RETURN).with(Proj::Index(idx)),
                );
                let next = g.local(Ty::USIZE);
                g.set(
                    next,
                    Rvalue::wrapping(
                        IntOp::WrappingAdd,
                        Ty::USIZE,
                        copy(idx),
                        Operand::Const(Const::Int(1, Ty::USIZE)),
                    ),
                );
                g.set(idx, Rvalue::Use(copy(next)));
                g.goto(head);
                g.start(done);
            }
        }
        _ => g.set(RETURN, Rvalue::Use(Operand::Copy(deref(a)))),
    }
    g.term(Term::Return);
    g
}

// --- dropping -------------------------------------------------------------------------------

fn drop(ty: &Ty, env: &Env, mut g: G) -> G {
    let a = 1;
    match ty {
        // A `dyn` value is dropped by the code its table names, when there is any: a type
        // with nothing to drop has a null entry.
        Ty::Dyn(_) => {
            let fn_ty = Ty::FnPtr(vec![Ty::ptr(Ty::U8)], Box::new(Ty::Unit));
            let mut emit = |ty: Ty, rv: Rvalue| {
                let local = g.local(ty);
                g.set(local, rv);
                local
            };
            if let Some((function, data)) = crate::dynamic::callee(
                &copy(a),
                crate::dynamic::DROP_SLOT,
                fn_ty.clone(),
                &mut emit,
            ) {
                let address = g.local(Ty::USIZE);
                g.set(address, Rvalue::Cast(function.clone(), fn_ty, Ty::USIZE));
                let (run, done) = (g.block(), g.block());
                g.term(Term::Switch { value: copy(address), cases: vec![(0, done)], default: run });
                g.start(run);
                g.call(Callee::Ptr(function), vec![data], Ty::Unit);
                g.goto(done);
                g.start(done);
            }
        }
        Ty::Adt(id, targs) => {
            let Some(adt) = env.adt(*id) else {
                g.term(Term::Return);
                return g;
            };
            if let Some(d) = adt.drop_fn {
                g.call(Callee::Fn(d, targs.clone()), vec![copy(a)], Ty::Unit);
            }
            let drop_fields = |g: &mut G, variant: Option<u32>| {
                for (i, fty) in field_tys(adt, targs, variant).into_iter().enumerate() {
                    if needs_drop(&fty, env) {
                        g.drop_place(field_place(&deref(a), variant, i as u32));
                    }
                }
            };
            match &adt.kind {
                AdtKind::Struct(_) => drop_fields(&mut g, None),
                AdtKind::Enum(variants) => {
                    let d = g.local(DISCR_TY);
                    g.set(d, Rvalue::Discriminant(deref(a)));
                    let dispatch = g.cur;
                    let done = g.block();
                    let mut cases = Vec::new();
                    for (v, variant) in variants.iter().enumerate() {
                        let any =
                            variant.fields.iter().any(|f| needs_drop(&f.ty.subst(targs), env));
                        if !any {
                            continue;
                        }
                        let block = g.block();
                        cases.push((v as u64, block));
                        g.start(block);
                        drop_fields(&mut g, Some(v as u32));
                        g.goto(done);
                    }
                    g.start(dispatch);
                    g.term(Term::Switch { value: copy(d), cases, default: done });
                    g.start(done);
                }
            }
        }
        Ty::Array(elem, n) if *n > 0 && needs_drop(elem, env) => {
            let idx = g.local(Ty::USIZE);
            g.set(idx, Rvalue::Use(Operand::Const(Const::Int(0, Ty::USIZE))));
            let (head, body_b, done) = (g.block(), g.block(), g.block());
            g.goto(head);
            g.start(head);
            let cond = g.local(Ty::Bool);
            g.set(
                cond,
                Rvalue::BinOp(
                    BinOp::Lt,
                    copy(idx),
                    Operand::Const(Const::Int(*n as i128, Ty::USIZE)),
                ),
            );
            g.term(Term::Switch { value: copy(cond), cases: vec![(0, done)], default: body_b });
            g.start(body_b);
            g.drop_place(deref(a).with(Proj::Index(idx)));
            let next = g.local(Ty::USIZE);
            g.set(
                next,
                Rvalue::wrapping(
                    IntOp::WrappingAdd,
                    Ty::USIZE,
                    copy(idx),
                    Operand::Const(Const::Int(1, Ty::USIZE)),
                ),
            );
            g.set(idx, Rvalue::Use(copy(next)));
            g.goto(head);
            g.start(done);
        }
        _ => {}
    }
    g.term(Term::Return);
    g
}
