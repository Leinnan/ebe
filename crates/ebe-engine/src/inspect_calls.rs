//! Where calls happen inside a function: the loops, branches and closures of its source that
//! surround each call site. Feeds the `loop_depth`/`conditional` of graph call edges and the
//! per-function call outline of `ebe inspect --serve`.

use ebe_inspect_model::{CallKind, CallOutline, InspectScope, LoopKind, OutlineKind, OutlineNode};
use std::collections::{BTreeSet, HashSet};

use ebe_mir::mir::{Body, Callee, Const, Glue, Operand, Stmt, Term, place_ty};
use ebe_sema::scope::{AdtKind, Env};
use ebe_sema::ty::{DefId, Ty};
use ebe_syntax::ast::{self, AstNode, ElseBranch};
use ebe_syntax::{SyntaxKind, SyntaxNode};

use crate::Session;

/// A part of a function body that calls inside it run under: a loop, a branch or a closure.
#[derive(Debug, Clone)]
pub(crate) struct Region {
    pub kind: OutlineKind,
    /// The bytes a call must start in to be inside: a `for` loop's body (its iterable runs
    /// once), a `while` loop's condition and body, an `if` branch, a `match` arm, a closure.
    pub range: (u32, u32),
}

impl Region {
    fn contains(&self, offset: u32) -> bool {
        self.range.0 <= offset && offset < self.range.1
    }
}

fn range(node: &SyntaxNode) -> (u32, u32) {
    let r = node.text_range();
    (r.start().into(), r.end().into())
}

/// The source between `start` and `end` on one line: whitespace runs collapsed, at most
/// about 60 characters.
fn snippet(text: &str, start: u32, end: u32) -> String {
    let raw = text.get(start as usize..end.max(start) as usize).unwrap_or("");
    let mut out = String::new();
    for word in raw.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    let out = out.trim_end_matches('{').trim_end().to_string();
    if out.chars().count() > 60 {
        let cut: String = out.chars().take(57).collect();
        format!("{cut}…")
    } else {
        out
    }
}

/// Every loop, branch, `match` and closure of the file under `root`, outer ones before the
/// ones inside them. `text` is the file's source.
pub(crate) fn control_regions(root: &SyntaxNode, text: &str) -> Vec<Region> {
    let mut regions = Vec::new();
    for node in root.descendants() {
        let (start, end) = range(&node);
        match node.kind() {
            SyntaxKind::FOR_EXPR => {
                let Some(e) = ast::ForExpr::cast(node) else { continue };
                let Some(body) = e.body() else { continue };
                let body = range(body.syntax());
                regions.push(Region {
                    kind: OutlineKind::Loop {
                        loop_kind: LoopKind::For,
                        header: snippet(text, start, body.0),
                    },
                    range: body,
                });
            }
            SyntaxKind::WHILE_EXPR => {
                let Some(e) = ast::WhileExpr::cast(node) else { continue };
                let cond = e
                    .let_cond()
                    .map(|c| range(c.syntax()))
                    .or_else(|| e.cond().map(|c| range(c.syntax())));
                let body = e.body().map_or((end, end), |b| range(b.syntax()));
                regions.push(Region {
                    kind: OutlineKind::Loop {
                        loop_kind: LoopKind::While,
                        header: snippet(text, start, body.0),
                    },
                    range: (cond.map_or(body.0, |c| c.0), end),
                });
            }
            SyntaxKind::LOOP_EXPR => {
                let Some(e) = ast::LoopExpr::cast(node) else { continue };
                let Some(body) = e.body() else { continue };
                let body = range(body.syntax());
                regions.push(Region {
                    kind: OutlineKind::Loop {
                        loop_kind: LoopKind::Loop,
                        header: snippet(text, start, body.0),
                    },
                    range: body,
                });
            }
            SyntaxKind::IF_EXPR => {
                let Some(e) = ast::IfExpr::cast(node) else { continue };
                let Some(then) = e.then_branch() else { continue };
                let then = range(then.syntax());
                regions.push(Region {
                    kind: OutlineKind::If { cond: snippet(text, start, then.0) },
                    range: then,
                });
                match e.else_branch() {
                    Some(ElseBranch::Block(block)) => {
                        regions
                            .push(Region { kind: OutlineKind::Else, range: range(block.syntax()) });
                    }
                    // `else if`: the inner `if` runs only when this one's condition is false,
                    // its condition included.
                    Some(ElseBranch::If(inner)) => {
                        regions
                            .push(Region { kind: OutlineKind::Else, range: range(inner.syntax()) });
                    }
                    None => {}
                }
            }
            SyntaxKind::MATCH_EXPR => {
                let Some(e) = ast::MatchExpr::cast(node) else { continue };
                let head_end = e.scrutinee().map_or(start, |s| range(s.syntax()).1);
                regions.push(Region {
                    kind: OutlineKind::Match { scrutinee: snippet(text, start, head_end) },
                    range: (start, end),
                });
            }
            SyntaxKind::MATCH_ARM => {
                let Some(arm) = ast::MatchArm::cast(node) else { continue };
                let head_end = arm.expr().map_or(end, |x| range(x.syntax()).0);
                let pattern = snippet(text, start, head_end);
                let pattern = pattern.trim_end_matches("=>").trim_end().to_string();
                regions
                    .push(Region { kind: OutlineKind::MatchArm { pattern }, range: (start, end) });
            }
            SyntaxKind::CLOSURE_EXPR => {
                let Some(e) = ast::ClosureExpr::cast(node) else { continue };
                let head_end = e.body().map_or(end, |b| range(b.syntax()).0);
                regions.push(Region {
                    kind: OutlineKind::Closure { params: snippet(text, start, head_end) },
                    range: (start, end),
                });
            }
            _ => {}
        }
    }
    regions
}

/// Whether the closure body at `span` is a closure the source writes. One that is not was
/// made by the compiler for a function passed where a closure is taken, and only calls it.
pub(crate) fn written_closure(regions: &[Region], span: (u32, u32)) -> bool {
    regions.iter().any(|r| matches!(r.kind, OutlineKind::Closure { .. }) && r.range.0 == span.0)
}

/// Where the decisions of the file under `root` are written, in order: each `if` (an
/// `else if` is one more), `while` and `for`, each arm of a `match` after its first, each
/// guard of an arm, each `&&` and `||`, and each `?`. A `loop` decides nothing by itself.
pub(crate) fn decision_points(root: &SyntaxNode) -> Vec<u32> {
    let mut out = Vec::new();
    for node in root.descendants() {
        let start = range(&node).0;
        match node.kind() {
            SyntaxKind::IF_EXPR
            | SyntaxKind::WHILE_EXPR
            | SyntaxKind::FOR_EXPR
            | SyntaxKind::TRY_EXPR
            | SyntaxKind::MATCH_GUARD => {
                out.push(start);
            }
            SyntaxKind::BIN_EXPR => {
                if matches!(
                    ast::BinExpr::cast(node).and_then(|e| e.op()),
                    Some(ast::BinaryOp::And | ast::BinaryOp::Or)
                ) {
                    out.push(start);
                }
            }
            SyntaxKind::MATCH_ARM_LIST => {
                out.extend(
                    node.children()
                        .filter(|arm| arm.kind() == SyntaxKind::MATCH_ARM)
                        .skip(1)
                        .map(|arm| range(&arm).0),
                );
            }
            _ => {}
        }
    }
    out.sort_unstable();
    out
}

/// The cyclomatic complexity of the function written at `span`: the decisions in it, those
/// of its closures included, plus one. Code the compiler adds (bounds and division checks,
/// drops) is not counted, and neither is an early `return`, which decides nothing.
pub(crate) fn complexity(decisions: &[u32], span: (u32, u32)) -> usize {
    let from = decisions.partition_point(|at| *at < span.0);
    let to = decisions.partition_point(|at| *at < span.1);
    to.saturating_sub(from) + 1
}

/// How many loops the call starting at `offset` is in, and whether a branch or `match` arm
/// decides if it runs.
pub(crate) fn site_context(regions: &[Region], offset: u32) -> (u8, bool) {
    let mut loops = 0u8;
    let mut conditional = false;
    for region in regions.iter().filter(|r| r.contains(offset)) {
        match region.kind {
            OutlineKind::Loop { .. } => loops = loops.saturating_add(1),
            OutlineKind::If { .. } | OutlineKind::Else | OutlineKind::MatchArm { .. } => {
                conditional = true
            }
            _ => {}
        }
    }
    (loops, conditional)
}

/// The call sites of `bodies` (a function and the closures written in it) nested in the
/// `regions` of the function that contain them, in source order. Regions with no call
/// inside are left out; an `else` holding only an `if` becomes that `if` as `else if …`.
pub(crate) fn nest_calls(
    regions: &[Region],
    calls: Vec<OutlineNode>,
    line_of: impl Fn(u32) -> u32,
) -> Vec<OutlineNode> {
    // Regions first (outer before inner at the same start), then calls by position.
    let mut items: Vec<(u32, u32, bool, usize)> = Vec::new();
    for (i, region) in regions.iter().enumerate() {
        items.push((region.range.0, region.range.1, true, i));
    }
    for (i, call) in calls.iter().enumerate() {
        items.push((call.span.0, call.span.0, false, i));
    }
    items.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.3.cmp(&b.3))
    });

    struct Open {
        node: OutlineNode,
        end: u32,
    }
    fn attach(stack: &mut [Open], root: &mut Vec<OutlineNode>, node: OutlineNode) {
        match stack.last_mut() {
            Some(parent) => parent.node.children.push(node),
            None => root.push(node),
        }
    }
    let mut root: Vec<OutlineNode> = Vec::new();
    let mut stack: Vec<Open> = Vec::new();
    let mut calls: Vec<Option<OutlineNode>> = calls.into_iter().map(Some).collect();
    for (start, end, is_region, index) in items {
        while stack
            .last()
            .is_some_and(|open| !(start < open.end && (!is_region || end <= open.end)))
        {
            let open = stack.pop().expect("an open region");
            attach(&mut stack, &mut root, open.node);
        }
        if is_region {
            let region = &regions[index];
            stack.push(Open {
                node: OutlineNode {
                    line: line_of(region.range.0),
                    span: region.range,
                    kind: region.kind.clone(),
                    children: Vec::new(),
                },
                end: region.range.1,
            });
        } else if let Some(call) = calls[index].take() {
            attach(&mut stack, &mut root, call);
        }
    }
    while let Some(open) = stack.pop() {
        attach(&mut stack, &mut root, open.node);
    }
    prune(root)
}

/// Leave out regions with no call inside, keeping an empty `if` in front of a kept `else`
/// so the `else` still reads right.
fn prune(nodes: Vec<OutlineNode>) -> Vec<OutlineNode> {
    let nodes: Vec<OutlineNode> = nodes
        .into_iter()
        .map(|mut node| {
            node.children = prune(std::mem::take(&mut node.children));
            simplify(node)
        })
        .collect();
    let keep: Vec<bool> = (0..nodes.len())
        .map(|i| {
            let node = &nodes[i];
            matches!(node.kind, OutlineKind::Call { .. })
                || !node.children.is_empty()
                || (matches!(node.kind, OutlineKind::If { .. })
                    && nodes.get(i + 1).is_some_and(|next| {
                        next.kind == OutlineKind::Else && !next.children.is_empty()
                    }))
        })
        .collect();
    nodes.into_iter().zip(keep).filter_map(|(node, keep)| keep.then_some(node)).collect()
}

/// An `else` whose only content is an `if` reads as `else if …`.
fn simplify(node: OutlineNode) -> OutlineNode {
    if node.kind == OutlineKind::Else
        && node.children.len() == 1
        && matches!(node.children[0].kind, OutlineKind::If { .. })
    {
        let mut inner = node.children.into_iter().next().expect("one child");
        if let OutlineKind::If { cond } = &mut inner.kind
            && !cond.starts_with("else ")
        {
            *cond = format!("else {cond}");
        }
        return inner;
    }
    node
}

/// Each call of `body` as `(callee, kind, term span)`: symbol callees with their [CallKind]
/// (a call for a type parameter or a `dyn` value ends at the method its trait declares),
/// calls of closures and function pointers as `<indirect>`, compiler glue as `glue::…`.
pub(crate) fn body_calls(body: &Body, env: &Env) -> Vec<(CallTarget, (u32, u32))> {
    let mut out = Vec::new();
    for block in &body.blocks {
        let Term::Call { callee, .. } = &block.term else { continue };
        let target = match callee {
            Callee::Fn(def, _) => {
                let kind = if env.fn_sig(*def).is_some_and(|s| s.is_extern) {
                    CallKind::ExternC
                } else {
                    CallKind::Direct
                };
                CallTarget::Def(*def, kind)
            }
            Callee::TraitFn(def, _) => CallTarget::Def(*def, CallKind::TraitDispatch),
            // a method of a `dyn` value is a known method of a known trait; what a closure
            // or a function pointer runs is not known
            Callee::Ptr(function) | Callee::Value(function) => {
                match ebe_mir::dynamic::called_method(body, block, function, env) {
                    Some(def) => CallTarget::Def(def, CallKind::DynDispatch),
                    None => CallTarget::Indirect,
                }
            }
            Callee::Glue(g, ty) => {
                CallTarget::Glue(format!("glue::{g:?}<{}>", env.display(ty, &body.generics)))
            }
            Callee::Order(_, ty) => {
                CallTarget::Glue(format!("glue::Cmp<{}>", env.display(ty, &body.generics)))
            }
            Callee::ConstAssert(_) => continue,
        };
        out.push((target, block.term_span));
    }
    out
}

/// What `body` uses without calling it, as `(definition, kind, span)`: the destructors of
/// the values it drops ([CallKind::ImplicitDrop]), the functions it uses as values
/// ([CallKind::FnValue]) and the statics it uses ([CallKind::StaticUse]).
pub(crate) fn body_uses(body: &Body, env: &Env) -> Vec<(DefId, CallKind, (u32, u32))> {
    let mut out = Vec::new();
    let operand = |operand: &Operand,
                   span: (u32, u32),
                   out: &mut Vec<(DefId, CallKind, (u32, u32))>| match operand {
        // a static is read through its initializer, which is passed to the runtime by name
        Operand::Const(Const::Fn(def, _)) if env.static_sig(*def).is_some() => {
            out.push((*def, CallKind::StaticUse, span))
        }
        Operand::Const(Const::Fn(def, _)) => out.push((*def, CallKind::FnValue, span)),
        Operand::Const(Const::StaticBlock(def)) => out.push((*def, CallKind::StaticUse, span)),
        _ => {}
    };
    let dropped = |ty: &Ty, span: (u32, u32), out: &mut Vec<(DefId, CallKind, (u32, u32))>| {
        let mut found = BTreeSet::new();
        destructors(ty, env, 0, &mut HashSet::new(), &mut found);
        out.extend(found.into_iter().map(|def| (def, CallKind::ImplicitDrop, span)));
    };
    for block in &body.blocks {
        for (stmt, &span) in block.stmts.iter().zip(&block.spans) {
            if let Stmt::Assign(_, rvalue) = stmt {
                ebe_mir::inspect::for_each_rvalue_operand(rvalue, |op| operand(op, span, &mut out));
            }
        }
        let span = block.term_span;
        match &block.term {
            Term::Switch { value, .. } => operand(value, span, &mut out),
            Term::Call { callee, args, .. } => {
                match callee {
                    Callee::Ptr(function) | Callee::Value(function) => {
                        operand(function, span, &mut out)
                    }
                    Callee::Glue(Glue::Drop, ty) => dropped(ty, span, &mut out),
                    _ => {}
                }
                for arg in args {
                    operand(arg, span, &mut out);
                }
            }
            Term::Drop { place, .. } => {
                dropped(&place_ty(&body.locals, place, env), span, &mut out)
            }
            Term::Goto(_) | Term::Return | Term::Unreachable => {}
        }
    }
    out
}

/// The destructors that dropping a value of type `ty` runs or may run: its own, those of
/// its fields, and those of its type arguments (a `Vec<Guard>` drops its `Guard`s, though
/// no field of it is one).
fn destructors(
    ty: &Ty,
    env: &Env,
    depth: usize,
    seen: &mut HashSet<Ty>,
    out: &mut BTreeSet<DefId>,
) {
    if depth > 32 || !seen.insert(ty.clone()) {
        return;
    }
    match ty {
        Ty::Adt(id, targs) => {
            let Some(adt) = env.adt(*id) else { return };
            out.extend(adt.drop_fn);
            let fields: Vec<&ebe_sema::scope::FieldDef> = match &adt.kind {
                AdtKind::Struct(fields) => fields.iter().collect(),
                AdtKind::Enum(variants) => variants.iter().flat_map(|v| v.fields.iter()).collect(),
            };
            for field in fields {
                destructors(&field.ty.subst(targs), env, depth + 1, seen, out);
            }
            for targ in targs {
                destructors(targ, env, depth + 1, seen, out);
            }
        }
        Ty::Array(elem, _) => destructors(elem, env, depth + 1, seen, out),
        _ => {}
    }
}

pub(crate) enum CallTarget {
    Def(DefId, CallKind),
    Indirect,
    Glue(String),
}

impl Session<'_> {
    /// The calls of the function `symbol` in source order, nested in the loops, branches,
    /// `match` arms and closures they are written in. `scope` decides which targets count as
    /// in scope (have a node in the graph of that scope).
    pub fn inspect_call_outline(
        &mut self,
        symbol: &str,
        scope: InspectScope,
    ) -> Result<CallOutline, String> {
        let (def, stable_id, qualified, logical) = self.resolve_symbol(symbol)?;
        let packages = self.packages();
        let env = packages.env.clone();
        let symbol_ids = crate::inspect::build_symbol_ids(&env);
        let (checked, _) =
            self.checked(&logical).ok_or_else(|| format!("cannot type-check `{logical}`"))?;
        let body = checked
            .mir
            .iter()
            .find(|b| b.def == def)
            .ok_or_else(|| format!("function `{qualified}` has no MIR body"))?
            .clone();
        let closures: Vec<Body> = checked
            .mir
            .iter()
            .filter(|b| ebe_sema::hir::closure_owner(b.def) == Some(def))
            .cloned()
            .collect();
        let text = self.text(&logical).map(|(t, _)| t.to_string()).unwrap_or_default();
        let regions: Vec<Region> = match self.parse(&logical) {
            Some(parse) => control_regions(&parse.parse.syntax(), &text)
                .into_iter()
                .filter(|r| body.span.0 <= r.range.0 && r.range.1 <= body.span.1)
                .collect(),
            None => Vec::new(),
        };
        let line_of = |offset: u32| body.lines.line_of(offset);

        let mut calls = Vec::new();
        for b in std::iter::once(&body).chain(&closures) {
            // as in the graph: a function passed where a closure is taken is used as a value
            let passed = b.def != def && !written_closure(&regions, b.span);
            for (target, span) in body_calls(b, &env) {
                let kind = match target {
                    CallTarget::Def(target_def, call_kind) => {
                        let Some((id, q)) = symbol_ids.get(&target_def) else { continue };
                        let in_scope =
                            self.logical_of(target_def.file).is_some_and(|file| scope.wants(&file));
                        let call_kind = if passed && call_kind == CallKind::Direct {
                            CallKind::FnValue
                        } else {
                            call_kind
                        };
                        OutlineKind::Call {
                            target: id.clone(),
                            target_qualified: q.clone(),
                            call_kind,
                            in_scope,
                        }
                    }
                    CallTarget::Indirect => OutlineKind::Call {
                        target: "<indirect>".into(),
                        target_qualified: "indirect call".into(),
                        call_kind: CallKind::ClosureOrDyn,
                        in_scope: true,
                    },
                    CallTarget::Glue(name) => OutlineKind::Call {
                        target: name.clone(),
                        target_qualified: name,
                        call_kind: CallKind::DerivedGlue,
                        in_scope: true,
                    },
                };
                calls.push(OutlineNode { line: line_of(span.0), span, kind, children: Vec::new() });
            }
            // what runs or is named there without a call of it being written, as the graph
            // has it: destructors the scope can show, functions used as values, statics
            for (target, call_kind, span) in body_uses(b, &env) {
                let Some((id, q)) = symbol_ids.get(&target) else { continue };
                let in_scope = self.logical_of(target.file).is_some_and(|file| scope.wants(&file));
                if call_kind == CallKind::ImplicitDrop && !in_scope {
                    continue;
                }
                let kind = OutlineKind::Call {
                    target: id.clone(),
                    target_qualified: q.clone(),
                    call_kind,
                    in_scope,
                };
                calls.push(OutlineNode { line: line_of(span.0), span, kind, children: Vec::new() });
            }
        }
        calls.sort_by_key(|c| c.span.0);
        calls.dedup_by(|a, b| a.span == b.span && a.kind == b.kind);
        let nodes = nest_calls(&regions, calls, line_of);
        Ok(CallOutline {
            symbol_id: stable_id,
            qualified,
            file: logical,
            start_line: line_of(body.span.0),
            end_line: line_of(body.span.1),
            nodes,
        })
    }
}
