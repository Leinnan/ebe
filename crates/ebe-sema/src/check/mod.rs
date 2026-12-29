//! The type checker: turns the AST of each function body into typed HIR.

use std::collections::{HashMap, HashSet};

use ebe_syntax::ast::{self, AstNode};
use ebe_syntax::{SyntaxKind, SyntaxNode};
use serde::{Deserialize, Serialize};

use crate::exhaust;
use crate::hir::*;
use crate::infer::{InferTable, VarKind};
use crate::item_tree::{DefAst, SelfKind, VariantKind, def_asts, lit_value, lower_type, span};
use crate::scope::{
    AdtKind, Bound, Env, FnSig, Hidden, LangTrait, Marker, PackageScope, Res, Resolver, TyCx,
};
use crate::traits::{self, Method};
use crate::ty::{
    ClosureKind, Code, DefId, DiagData, Diagnostic, DynTy, FileId, FloatTy, IntTy, Lit, Proj,
    Severity, Span, TraitRef, Ty,
};

/// What a name in the source refers to; drives hover, go-to-definition and semantic tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Symbol {
    Def(DefId),
    Variant(DefId, u32),
    Field(DefId, Option<u32>, u32),
    Local {
        decl: Span,
        mutable: bool,
        param: bool,
    },
    Package(String),
    Builtin(String),
    TypeParam,
    Primitive,
    /// A file that `include_str` or `include_bytes` names, by where it is.
    File(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdeRef {
    pub span: Span,
    pub symbol: Symbol,
    /// Pre-rendered hover text for symbols whose description is local to this file.
    pub detail: Option<String>,
    pub decl: bool,
    /// The name stands for a field and a variable at once, as `x` does in `Point { x }`.
    /// Renaming one of the two has to spell the other out.
    #[serde(default)]
    pub shorthand: bool,
}

#[derive(Default)]
pub struct FileCheck {
    pub bodies: Vec<Body>,
    pub diagnostics: Vec<Diagnostic>,
    pub refs: Vec<IdeRef>,
    /// The type of every expression whose type is known, by where the expression is
    /// written. An editor completes `value.` from the entry that ends at the dot.
    pub types: Vec<(Span, Ty)>,
    /// The inferred types of bindings, keyed by their declaration spans.
    pub local_types: Vec<(Span, Ty)>,
}

/// A loop being checked: what `break` and `continue` inside it may name and leave.
pub(super) struct LoopFrame {
    label: Option<String>,
    /// A `loop`, which a `break` may leave with a value; `while` and `for` end with `()`.
    valued: bool,
    /// Something breaks out of it.
    broken: bool,
    /// The type of the values it is left with, once a `break` has said.
    value: Option<Ty>,
}

impl LoopFrame {
    fn new(label: Option<String>, valued: bool) -> LoopFrame {
        LoopFrame { label, valued, broken: false, value: None }
    }
}

/// How many values in a row a method or a field is looked for behind: a `Box<Box<T>>`
/// gives access to a `T` in two steps. A type that gives access to itself has no end.
const MAX_AUTO_DEREF: usize = 8;

pub const BUILTIN_FNS: &[&str] = &[
    "println",
    "print",
    "eprintln",
    "eprint",
    "format",
    "panic",
    "assert",
    "const_assert",
    "size_of",
    "align_of",
    "debug_assertions",
    "development_build",
    "needs_drop",
    "is_copy",
    "type_id",
    "type_name",
    "null",
    "slice_from_raw",
    "str_from_raw",
    "hash_of",
    "forget",
    "fmt_into",
    "format_into",
    "assert_eq",
    "assert_ne",
    "slice_from_raw_mut",
    "type_info",
    "schema_info",
    "openapi_json",
    "api_info",
    "drop_in_place",
    "atomic_load",
    "atomic_store",
    "atomic_swap",
    "atomic_cas",
    "atomic_add",
    "atomic_sub",
    "atomic_and",
    "atomic_or",
    "atomic_xor",
    "caller_location",
    "frame_address",
    "unreachable",
    "todo",
    "debug_into",
    "int_wrapping_add",
    "int_wrapping_sub",
    "int_wrapping_mul",
    "int_add_overflows",
    "int_sub_overflows",
    "int_mul_overflows",
    "int_mul_high",
    "int_leading_zeros",
    "int_trailing_zeros",
    "int_count_ones",
    "int_rotate_left",
    "int_rotate_right",
    "int_swap_bytes",
    "include_str",
    "include_bytes",
    "app_name",
    "app_id",
    "app_version",
    "app_icon_png",
    "app_organization",
    "simd_add",
    "simd_sub",
    "simd_mul",
    "simd_div",
    "simd_min",
    "simd_max",
    "simd_and",
    "simd_or",
    "simd_xor",
    "simd_neg",
    "simd_abs",
    "simd_sqrt",
    "simd_floor",
    "simd_ceil",
    "simd_trunc",
    "simd_round_even",
    "simd_mul_add",
    "simd_eq",
    "simd_ne",
    "simd_lt",
    "simd_le",
    "simd_gt",
    "simd_ge",
    "simd_select",
    "simd_splat",
    "simd_cast",
    "simd_bits",
];

/// A file named by `include_str` or `include_bytes`, as the one who checks a file finds it.
#[derive(Debug, Clone)]
pub struct IncludeFile {
    /// The hash of the contents, by which the code generator asks for them.
    pub hash: [u8; 32],
    pub len: u64,
    /// The contents are UTF-8, as `include_str` needs them to be.
    pub utf8: bool,
    /// Where the file is, for hover text and going to it.
    pub path: String,
}

/// Finds the file an `include_str` or `include_bytes` names, relative to the file being
/// checked, or says why it cannot.
pub type IncludeReader<'a> = &'a dyn Fn(&str) -> Result<IncludeFile, String>;

/// No file can be included: for checking without a file system.
pub fn no_includes(_: &str) -> Result<IncludeFile, String> {
    Err("files cannot be included here".to_string())
}

/// Type-check one file for CLI builds and diagnostics (omits IDE reference/type tables).
pub fn check_file(
    file: FileId,
    source: &ast::SourceFile,
    env: &Env,
    include: IncludeReader,
) -> FileCheck {
    check_file_with(file, source, env, include, false)
}

/// Type-check one file including IDE reference and expression-type tables.
pub fn check_file_for_ide(
    file: FileId,
    source: &ast::SourceFile,
    env: &Env,
    include: IncludeReader,
) -> FileCheck {
    check_file_with(file, source, env, include, true)
}

/// The types that the functions of a file that return `impl Trait` put behind them, `None`
/// for one a body does not settle. Nothing else is checked, and nothing is reported.
pub fn hidden_types(
    file: FileId,
    source: &ast::SourceFile,
    env: &Env,
    include: IncludeReader,
) -> Vec<(DefId, Vec<Option<Ty>>)> {
    let mut out = Vec::new();
    let Some(scope) = env.scope_for_file(file) else { return out };
    let keys = scope.def_keys.get(&file);
    for (position, def_ast) in def_asts(source, &scope.features).into_iter().enumerate() {
        let Some(&index) = keys.and_then(|keys| keys.get(position)) else { continue };
        let id = DefId { file, index };
        let DefAst::Fn(f) = def_ast else { continue };
        let Some(sig) = env.fn_sig(id).filter(|sig| !sig.opaques.is_empty()) else { continue };
        let Some(body) = f.body() else { continue };
        // `collect_ide` leaves the types as they are written
        let (bodies, ..) =
            Checker::new(env, scope, file, sig, include, true, false).check_fn(&f, &body);
        if let Some(body) = bodies.into_iter().next() {
            out.push((id, body.hidden));
        }
    }
    out
}

fn check_file_with(
    file: FileId,
    source: &ast::SourceFile,
    env: &Env,
    include: IncludeReader,
    collect_ide: bool,
) -> FileCheck {
    let mut out = FileCheck::default();
    let Some(scope) = env.scope_for_file(file) else { return out };
    check_impls(file, env, &mut out.diagnostics);
    out.diagnostics.extend(crate::layout::layout_warnings(env, file));
    let test_file = env.is_test_file(file);
    if test_file {
        check_test_impls(file, env, &mut out.diagnostics);
    }
    let keys = scope.def_keys.get(&file);
    for (position, def_ast) in def_asts(source, &scope.features).into_iter().enumerate() {
        let Some(&index) = keys.and_then(|keys| keys.get(position)) else { continue };
        let id = DefId { file, index };
        let check_test_isolation = !test_file && !env.is_test_code(id);
        let (bodies, diags, refs) = match def_ast {
            DefAst::Fn(f) => {
                let (Some(sig), Some(body)) = (env.fn_sig(id), f.body()) else { continue };
                Checker::new(env, scope, file, sig, include, collect_ide, check_test_isolation)
                    .check_fn(&f, &body)
            }
            // the value a static starts as is the body of a function that returns it
            DefAst::Static(s) => {
                let (Some(sig), Some(value)) = (env.static_sig(id), s.value()) else { continue };
                Checker::new(
                    env,
                    scope,
                    file,
                    &sig.init,
                    include,
                    collect_ide,
                    check_test_isolation,
                )
                .check_static(&value, sig, sp(s.syntax()))
            }
            DefAst::Const(c) => {
                let (Some(sig), Some(value)) = (env.const_sig(id), c.value()) else { continue };
                if !sig.eval_in_mir {
                    continue;
                }
                let Some(init) = sig.init.as_deref() else { continue };
                Checker::new(env, scope, file, init, include, collect_ide, check_test_isolation)
                    .check_const(&value, &sig.ty, sp(c.syntax()))
            }
            _ => continue,
        };
        if collect_ide {
            for body in &bodies {
                out.types.extend(
                    body.exprs
                        .iter()
                        .filter(|e| e.span != (0, 0) && !e.ty.has_error() && !e.ty.has_infer())
                        .map(|e| (e.span, e.ty.clone())),
                );
                out.local_types.extend(
                    body.locals
                        .iter()
                        .filter(|l| l.span != (0, 0) && !l.ty.has_error() && !l.ty.has_infer())
                        .map(|l| (l.span, l.ty.clone())),
                );
            }
        }
        out.bodies.extend(bodies);
        out.diagnostics.extend(diags);
        if collect_ide {
            out.refs.extend(refs);
        }
    }
    // errors about names reached through an import that a cycle cut off; the cycle itself
    // is reported at its imports
    out.diagnostics.retain(|d| d.message != crate::ty::CUT_BY_CYCLE);
    out
}

/// An impl of a trait in a test file must be about something of the tests: an impl for a
/// type of the program would change how the program behaves while it is tested.
fn check_test_impls(file: FileId, env: &Env, diags: &mut Vec<Diagnostic>) {
    for imp in env.file_impls(file) {
        let own_type = match &imp.self_ty {
            Ty::Adt(id, _) => env.is_test_file(id.file),
            _ => false,
        };
        if !own_type && !env.is_test_file(imp.trait_ref.trait_id.file) {
            diags.push(Diagnostic::error(
                env.impl_span(imp.id).unwrap_or((0, 0)),
                "an impl in a test file must be for a type or of a trait the tests define: \
                 for a type of the program it would change the program while it is tested",
            ));
        }
    }
}

pub(super) fn sp(node: &SyntaxNode) -> Span {
    span(node.text_range())
}

/// Check every impl of a trait in a file against what the trait declares.
fn check_impls(file: FileId, env: &Env, diags: &mut Vec<Diagnostic>) {
    let impls = env.file_impls(file);
    if impls.is_empty() {
        return;
    }
    let names: HashMap<DefId, Span> =
        env.file_definitions(file).map(|(id, info)| (*id, info.name_span)).collect();
    for imp in impls {
        let Some(tr) = env.trait_def(imp.trait_ref.trait_id) else { continue };
        let header = env.impl_span(imp.id).unwrap_or((0, 0));
        // a method the trait gives a body need not be written again
        let missing: Vec<String> = tr
            .method_order
            .iter()
            .filter_map(|m| env.fn_sig(*m))
            .filter(|m| !m.has_body && !imp.methods.contains_key(&m.name))
            .map(|m| format!("`{}`", m.name))
            .collect();
        let shown = env.display(&imp.self_ty, &imp.generics);
        let assumed = traits::elaborate(env, &imp.bounds);
        let viewer = env.owner_of(file);
        let mut trait_args = vec![imp.self_ty.clone()];
        trait_args.extend(imp.trait_ref.args.iter().cloned());
        for sup in &tr.supertraits {
            let sup = sup.subst(&trait_args);
            if !traits::implements(env, &assumed, Some(viewer), &imp.self_ty, &sup) {
                let sup_name = env.trait_def(sup.trait_id).map_or("?", |t| t.name.as_str());
                let origin = format!(", which every type that implements `{}` has to be", tr.name);
                let message = match env.marker(sup.trait_id) {
                    Some(marker) => {
                        traits::blocked(env, &assumed, marker, &imp.self_ty).map(|found| {
                            traits::explain_blocked(
                                env,
                                &imp.generics,
                                &imp.self_ty,
                                marker,
                                &found,
                                &origin,
                            )
                        })
                    }
                    None => None,
                };
                diags.push(Diagnostic::error(
                    header,
                    message.unwrap_or_else(|| {
                        format!(
                            "`{shown}` does not implement `{sup_name}`, which every type that \
                             implements `{}` has to",
                            tr.name
                        )
                    }),
                ));
            }
        }
        if !missing.is_empty() {
            diags.push(Diagnostic::error(
                header,
                format!(
                    "the impl of `{}` for `{shown}` is missing {}",
                    tr.name,
                    missing.join(", ")
                ),
            ));
        }
        for (name, method) in &imp.methods {
            let span = names.get(method).copied().unwrap_or(header);
            let Some(declared) = tr.methods.get(name).and_then(|m| env.fn_sig(*m)) else {
                let hint = crate::ty::did_you_mean(name, tr.methods.keys().map(String::as_str));
                diags.push(Diagnostic::error(
                    span,
                    format!("`{name}` is not a method of trait `{}`{hint}", tr.name),
                ));
                continue;
            };
            let Some(sig) = env.fn_sig(*method) else { continue };
            // the trait's signature with `Self`, the trait's arguments and the method's own
            // type parameters as this impl has them
            let own = sig.generics.len() - sig.impl_arity as usize;
            let mut args = vec![imp.self_ty.clone()];
            args.extend(imp.trait_ref.args.iter().cloned());
            args.extend((0..own as u32).map(|i| Ty::Param(sig.impl_arity + i)));
            // associated types of the trait are what this impl says they are
            let norm = |ty: &Ty| traits::normalize(env, &assumed, Some(viewer), ty);
            let bounds = |sig: &FnSig, args: &[Ty]| -> Vec<Bound> {
                let mut own: Vec<Bound> = sig.bounds[sig.own_bounds as usize..]
                    .iter()
                    .map(|b| {
                        let b = b.subst(args);
                        Bound {
                            ty: norm(&b.ty),
                            trait_ref: TraitRef {
                                trait_id: b.trait_ref.trait_id,
                                args: b.trait_ref.args.iter().map(&norm).collect(),
                            },
                            assoc_eq: b.assoc_eq.iter().map(|(i, t)| (*i, norm(t))).collect(),
                        }
                    })
                    .collect();
                own.sort();
                own
            };
            let identity: Vec<Ty> = (0..sig.generics.len() as u32).map(Ty::Param).collect();
            let same = declared.generics.len() - declared.impl_arity as usize == own
                && bounds(declared, &args) == bounds(sig, &identity)
                && declared.self_kind == sig.self_kind
                && declared.unchecked == sig.unchecked
                && declared.params.len() == sig.params.len()
                && declared
                    .params
                    .iter()
                    .zip(&sig.params)
                    .all(|(d, s)| norm(&d.1.subst(&args)) == norm(&s.1))
                && norm(&declared.ret.subst(&args)) == norm(&sig.ret);
            // an impl that leaves an associated type out is reported for that
            let broken = imp.assoc_types.iter().any(Ty::has_error)
                || sig.ret.has_error()
                || sig.params.iter().any(|p| p.1.has_error());
            if !same && !broken {
                diags.push(Diagnostic::error(
                    span,
                    format!(
                        "`{name}` does not match the trait: `{}` declares it as `{}`",
                        tr.name,
                        env.display_sig(declared)
                    ),
                ));
            }
        }
    }
}

enum RefTarget {
    Symbol(Symbol),
    Local(LocalId),
    Field(DefId, Option<u32>, u32, Ty),
}

pub(super) struct PendingRef {
    span: Span,
    target: RefTarget,
    decl: bool,
}

/// Lazy description of why a trait bound was required, formatted only when the bound fails.
#[derive(Clone)]
pub(super) enum BoundOrigin {
    Empty,
    Text(String),
    Fn { id: DefId, bound_index: u32 },
}

impl BoundOrigin {
    pub(super) fn format(&self, env: &Env) -> String {
        match self {
            BoundOrigin::Empty => String::new(),
            BoundOrigin::Text(s) => s.clone(),
            BoundOrigin::Fn { id, bound_index } => {
                if let Some(sig) = env.fn_sig(*id)
                    && let Some(bound) = sig.bounds.get(*bound_index as usize)
                {
                    format!(
                        ", which `{}` asks of `{}`",
                        sig.name,
                        env.display(&bound.ty, &sig.generics)
                    )
                } else {
                    String::new()
                }
            }
        }
    }
}

pub(super) enum Obligation {
    Numeric(Ty, Span),
    Integer(Ty, Span),
    Ordered(Ty, Span),
    IntOrBool(Ty, Span),
    Neg(Ty, Span),
    /// `unchecked` says whether the cast is written in unchecked code.
    Cast {
        from: Ty,
        to: Ty,
        span: Span,
        unchecked: bool,
    },
    IterCopy(Ty, Span),
    /// `[value; N]` duplicates `value` byte for byte.
    RepeatCopy(Ty, Span),
    /// `.clone()` of a value of this type.
    Clone(Ty, Span),
    /// `type_info::<T>()` of this type.
    Reflect(Ty, Span),
    /// `schema_info::<T>()` of this type.
    Schema(Ty, Span),
    /// `hash_of` a value of this type.
    Hash(Ty, Span),
    /// `==`, `<` and the like on values of this type.
    Compare(Ty, Span),
    /// A value printed with a precision, as in `{:.2}`.
    /// A float asked for by a placeholder: `{:.2}` (`false`) or `{:e}` (`true`).
    Precision(Ty, Span, bool),
    /// An atomic operation on a value of this type.
    Atomic(AtomicOp, Ty, Span),
    Int(IntOp, Ty, Span),
    /// A SIMD operation on values of the first type, giving one of the second where it gives
    /// another type.
    Simd(SimdOp, Ty, Ty, Span),
    /// A type argument has to implement a trait; `origin` says who asks.
    Bound {
        bound: Bound,
        span: Span,
        origin: BoundOrigin,
    },
    LitRange(i128, Ty, Span),
    /// A float literal without a suffix that is too large for an `f32`, should it be one.
    FloatRange(Ty, Span),
    /// An argument passed in the `...` of a C function.
    Variadic(Ty, Span),
}

pub(super) struct Seg {
    name: String,
    args: Option<ast::GenericArgs>,
    span: Span,
}

pub(super) fn segments(path: &ast::Path) -> Vec<Seg> {
    path.segments()
        .filter_map(|s| {
            let name = s.text()?;
            let span = match s.name_ref() {
                Some(n) => sp(n.syntax()),
                None => s
                    .syntax()
                    .first_token()
                    .map(|t| span(t.text_range()))
                    .unwrap_or_else(|| sp(s.syntax())),
            };
            Some(Seg { name, args: s.generic_args(), span })
        })
        .collect()
}

enum PathRes {
    Local(LocalId),
    /// Function with the generic arguments given on the type part of the path.
    Fn(DefId, Vec<Ty>, Option<ast::GenericArgs>),
    Const(DefId, Vec<Ty>),
    Static(DefId),
    Variant(DefId, u32, Vec<Ty>),
    Adt(DefId, Vec<Ty>),
    Builtin(String, Option<ast::GenericArgs>),
    /// A constant of a number type, such as `i32::MAX`.
    Lit(Lit, Ty),
    Err,
}

pub(super) struct Checker<'a> {
    env: &'a Env,
    include: IncludeReader<'a>,
    scope: &'a PackageScope,
    file: FileId,
    resolver: Resolver<'a>,
    sig: &'a FnSig,
    self_ty: Option<Ty>,
    exprs: Vec<Expr>,
    pats: Vec<Pat>,
    locals: Vec<Local>,
    params: Vec<LocalId>,
    scopes: Vec<HashMap<String, LocalId>>,
    local_consts: Vec<HashMap<String, (Ty, Lit)>>,
    infer: InferTable,
    diags: Vec<Diagnostic>,
    refs: Vec<PendingRef>,
    unchecked: u32,
    in_const: u32,
    /// `scopes.len()` when entering each enclosing `const { ... }` block, so outer runtime
    /// locals cannot be captured inside a `const` block.
    const_scope_depth: Vec<usize>,
    loops: Vec<LoopFrame>,
    in_defer: u32,
    obligations: Vec<Obligation>,
    matches: Vec<ExprId>,
    deferred_init: HashSet<LocalId>,
    /// How many patterns are being checked, one inside the other.
    pat_depth: u32,
    /// `[T]` views created implicitly for indexing and iteration, with the expression they
    /// view. Writing through such a view writes to that expression.
    views: HashMap<ExprId, ExprId>,
    /// Locals that are read somewhere, and locals that are assigned or mutably borrowed.
    used: HashSet<LocalId>,
    mutated: HashSet<LocalId>,
    /// Patterns of guarded match arms: a guard that fails must leave the value intact.
    guarded: Vec<PatId>,
    /// Places where one name is a field and a variable at once: `Point { x }`.
    shorthands: HashSet<Span>,
    /// Result type of the function or closure being checked: what `return` and `?` leave
    /// with.
    ret_ty: Ty,
    /// Where the result is written.
    ret_span: Span,
    /// For a function that returns `impl Trait`.
    hiding: Option<opaque::Hiding>,
    /// The closures around the code being checked, innermost last.
    closures: Vec<ClosureCx>,
    /// While an argument is checked against a parameter whose closure may be called more
    /// than once: what to say of that parameter.
    argument_of: Option<String>,
    /// Finished closures, each to become a function of its own.
    lifted: Vec<Lifted>,
    /// Calls and mentions of a method as its trait declares it. Which impl's method each
    /// one is can be told once every type is known.
    trait_calls: Vec<ExprId>,
    /// What has to hold of types that are still open in their parts.
    goals: Vec<goals::Goal>,
    /// What to add to "does not implement" for an operator on a reference, by its call.
    operator_hints: HashMap<ExprId, String>,
    /// What the function may take for granted about its type parameters.
    assumed: Vec<Bound>,
    /// The associated types of the trait or impl around, by the name they go by here.
    self_assoc: Vec<(String, Ty)>,
    /// Some type in the function had an associated type to look up: every type is gone
    /// over once more at the end.
    saw_proj: bool,
    /// A pointer to a `dyn` value that the expression being checked is expected to be:
    /// branches of different types meet in it.
    branch_target: Option<Ty>,
    /// A type with a `dyn` type in it that the next expression checked is expected to be.
    /// `expr` takes it, so it is never that of a later expression: a constructor or a
    /// literal gives it to its parts (`Some(Box::new(circle))` where an
    /// `Option<Box<dyn Shape>>` is expected), a block to its value, an `if` or a `match`
    /// to its branches.
    hint: Option<Ty>,
    /// `hint`, for the value of the next block checked.
    tail_hint: Option<Ty>,
    /// `a[i]` read through `Index::index`, and what a `Box` holds read through
    /// `Deref::deref`: the dereference, with the call, the reference to `a` given to it,
    /// `a` itself, and the method that gives the same place to write to. Writing there
    /// turns the call into one of that method.
    index_calls: HashMap<ExprId, ReachedPlace>,
    /// What a pointer type of the core library holds, read straight through its pointer
    /// in place of a call of `Deref::deref`: the dereference, with the value it is of.
    /// Writing there asks of the value what a call of `DerefMut::deref_mut` would.
    pointer_derefs: HashMap<ExprId, ExprId>,
    /// Where the body of each closure, by its index, changes a variable it captured: a
    /// `sync` closure may not.
    closure_writes: HashMap<u32, Vec<(LocalId, Span, String)>>,
    derefs_cache: HashMap<Ty, bool>,
    collect_ide: bool,
    check_test_isolation: bool,
}

/// A place read through a method of a trait: the call, the reference given to it, the
/// value the reference is to, and the trait and method that give the place to write to.
type ReachedPlace = (ExprId, ExprId, ExprId, (&'static str, &'static str));

/// A closure whose body is being checked.
pub(super) struct ClosureCx {
    /// Locals below this one belong to the code around the closure: using one captures it.
    first_local: LocalId,
    captures: Vec<LocalId>,
    /// Where the body changes a captured variable, with what it does to it.
    writes: Vec<(LocalId, Span, String)>,
}

/// A checked closure.
pub(super) struct Lifted {
    root: ExprId,
    env: LocalId,
    params: Vec<LocalId>,
    captures: Vec<LocalId>,
    ret: Ty,
    span: Span,
    once: bool,
    asked: Option<String>,
}

impl<'a> Checker<'a> {
    fn new(
        env: &'a Env,
        scope: &'a PackageScope,
        file: FileId,
        sig: &'a FnSig,
        include: IncludeReader<'a>,
        collect_ide: bool,
        check_test_isolation: bool,
    ) -> Self {
        let self_ty = sig.self_ty.clone();
        let mut bounds = sig.bounds.clone();
        if let Some(trait_id) = sig.trait_decl {
            // a method with a body in a trait is written for every type that implements it
            let args = (1..sig.impl_arity).map(Ty::Param).collect();
            let trait_ref = TraitRef { trait_id, args };
            bounds.insert(0, Bound { ty: Ty::Param(0), trait_ref, assoc_eq: Vec::new() });
        }
        let assumed = traits::elaborate(env, &bounds);
        // the associated types that can be named as they are: what the impl says they are,
        // or in a trait, whatever the impl for `Self` will say
        let names = |trait_id: DefId| {
            env.trait_def(trait_id).map(|t| t.assoc_types.as_slice()).unwrap_or(&[])
        };
        let self_assoc: Vec<(String, Ty)> =
            match (sig.trait_impl.and_then(|i| env.impl_def(i)), sig.trait_decl) {
                (Some(imp), _) => names(imp.trait_ref.trait_id)
                    .iter()
                    .cloned()
                    .zip(imp.assoc_types.iter().cloned())
                    .collect(),
                (None, Some(trait_id)) => names(trait_id)
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let trait_ref = TraitRef {
                            trait_id,
                            args: (1..sig.impl_arity).map(Ty::Param).collect(),
                        };
                        let proj = Proj { self_ty: Ty::Param(0), trait_ref, assoc: i as u32 };
                        (name.clone(), Ty::Proj(Box::new(proj)))
                    })
                    .collect(),
                (None, None) => Vec::new(),
            };
        Checker {
            env,
            include,
            scope,
            file,
            resolver: Resolver::for_file(env, scope, file),
            sig,
            self_ty,
            exprs: Vec::new(),
            pats: Vec::new(),
            locals: Vec::new(),
            params: Vec::new(),
            scopes: Vec::new(),
            local_consts: Vec::new(),
            infer: InferTable::default(),
            diags: Vec::new(),
            refs: Vec::new(),
            unchecked: sig.unchecked as u32,
            in_const: sig.is_const as u32,
            const_scope_depth: Vec::new(),
            loops: Vec::new(),
            in_defer: 0,
            obligations: Vec::new(),
            matches: Vec::new(),
            deferred_init: HashSet::new(),
            pat_depth: 0,
            views: HashMap::new(),
            used: HashSet::new(),
            mutated: HashSet::new(),
            guarded: Vec::new(),
            shorthands: HashSet::new(),
            ret_ty: sig.ret.clone(),
            closures: Vec::new(),
            argument_of: None,
            ret_span: (0, 0),
            hiding: None,
            lifted: Vec::new(),
            trait_calls: Vec::new(),
            goals: Vec::new(),
            operator_hints: HashMap::new(),
            assumed,
            self_assoc,
            saw_proj: sig.has_proj,
            branch_target: None,
            hint: None,
            tail_hint: None,
            index_calls: HashMap::new(),
            pointer_derefs: HashMap::new(),
            closure_writes: HashMap::new(),
            derefs_cache: HashMap::new(),
            collect_ide,
            check_test_isolation,
        }
    }
}

mod call;
mod closure;
mod expr;
mod finish;
mod goals;
mod helpers;
mod opaque;
mod pat;
mod trait_const;
