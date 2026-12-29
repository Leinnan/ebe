//! Static inspection of MIR bodies: cyclomatic complexity, structured CFG & ownership
//! timelines, backward/forward program slicing, and `Result`/`Option` error propagation flow.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use ebe_inspect_model::{
    CfgBlock, CfgEdge, CfgEdgeKind, FunctionFlow, LocalInfo, OwnershipEvent, OwnershipKind,
    SliceDirection, SliceResult, SourceSpan,
};
use ebe_sema::scope::{AdtKind, Env};
use ebe_sema::ty::{DefId, Span, Ty};

use crate::mir::{
    BlockIdx, Body, Callee, Const, Glue, LocalIdx, Operand, Place, Proj, RETURN, Rvalue, Stmt, Term,
};
use crate::mono::needs_drop;

/// Cyclomatic complexity of a MIR body: the number of decisions in it plus one, where a
/// block that can go on to `n` different blocks makes `n - 1` decisions. That is `E - N + 2`
/// of a graph in which every block that leaves the function (a `return`, a call that does
/// not return) has an edge to one exit: counted without that edge, each early `return`
/// took one off the result.
///
/// The branches the compiler adds (bounds and division checks, drop flags) are decisions
/// here too. `ebe inspect` counts the decisions written in the source instead, and uses
/// this for a body it has no source of.
pub fn cyclomatic_complexity(body: &Body) -> usize {
    let reachable = reachable_blocks(body);
    let mut decisions = 0;
    for (idx, block) in body.blocks.iter().enumerate() {
        if !reachable[idx] {
            continue;
        }
        let mut uniq = BTreeSet::new();
        block.term.for_each_successor(|succ| {
            uniq.insert(succ);
        });
        decisions += uniq.len().saturating_sub(1);
    }
    decisions + 1
}

/// Reachable blocks from entry block 0.
fn reachable_blocks(body: &Body) -> Vec<bool> {
    let mut visited = vec![false; body.blocks.len()];
    if body.blocks.is_empty() {
        return visited;
    }
    let mut queue = VecDeque::new();
    visited[0] = true;
    queue.push_back(0u32);
    while let Some(b) = queue.pop_front() {
        body.blocks[b as usize].term.for_each_successor(|succ| {
            let s = succ as usize;
            if s < visited.len() && !visited[s] {
                visited[s] = true;
                queue.push_back(succ);
            }
        });
    }
    visited
}

/// Predecessor lists for every block in `body`.
fn predecessors(body: &Body, reachable: &[bool]) -> Vec<Vec<BlockIdx>> {
    let mut preds = vec![Vec::new(); body.blocks.len()];
    for (idx, block) in body.blocks.iter().enumerate() {
        if !reachable[idx] {
            continue;
        }
        block.term.for_each_successor(|succ| {
            if let Some(list) = preds.get_mut(succ as usize)
                && !list.contains(&(idx as BlockIdx))
            {
                list.push(idx as BlockIdx);
            }
        });
    }
    preds
}

/// Iterative dominator sets over reachable blocks. `dom[b]` contains all blocks dominating `b`.
fn compute_dominators(body: &Body, reachable: &[bool]) -> Vec<BTreeSet<BlockIdx>> {
    let n = body.blocks.len();
    let all: BTreeSet<BlockIdx> = (0..n as BlockIdx).filter(|&i| reachable[i as usize]).collect();
    let mut dom = vec![BTreeSet::new(); n];
    if n == 0 || !reachable[0] {
        return dom;
    }
    for &b in &all {
        if b == 0 {
            dom[0].insert(0);
        } else {
            dom[b as usize] = all.clone();
        }
    }
    let preds = predecessors(body, reachable);
    let mut changed = true;
    while changed {
        changed = false;
        for &b in &all {
            if b == 0 {
                continue;
            }
            let mut iter = preds[b as usize].iter().copied();
            let Some(first) = iter.next() else { continue };
            let mut next = dom[first as usize].clone();
            for p in iter {
                next.retain(|x| dom[p as usize].contains(x));
            }
            next.insert(b);
            if next != dom[b as usize] {
                dom[b as usize] = next;
                changed = true;
            }
        }
    }
    dom
}

/// Post-dominator sets over reachable blocks, using virtual exit node `n`.
fn compute_post_dominators(body: &Body, reachable: &[bool]) -> Vec<BTreeSet<BlockIdx>> {
    let n = body.blocks.len();
    let exit = n as BlockIdx;
    let mut succs: Vec<Vec<BlockIdx>> = vec![Vec::new(); n + 1];
    for (idx, block) in body.blocks.iter().enumerate() {
        if !reachable[idx] {
            continue;
        }
        let mut s = block.term.successors();
        s.retain(|&x| reachable.get(x as usize).copied().unwrap_or(false));
        if s.is_empty() {
            succs[idx].push(exit);
        } else {
            succs[idx] = s;
        }
    }
    let mut all: BTreeSet<BlockIdx> =
        (0..n as BlockIdx).filter(|&i| reachable[i as usize]).collect();
    all.insert(exit);

    let mut pdom = vec![BTreeSet::new(); n + 1];
    for &b in &all {
        if b == exit {
            pdom[exit as usize].insert(exit);
        } else {
            pdom[b as usize] = all.clone();
        }
    }
    let mut changed = true;
    while changed {
        changed = false;
        for &b in &all {
            if b == exit {
                continue;
            }
            let mut iter = succs[b as usize].iter().copied();
            let Some(first) = iter.next() else { continue };
            let mut next = pdom[first as usize].clone();
            for s in iter {
                next.retain(|x| pdom[s as usize].contains(x));
            }
            next.insert(b);
            if next != pdom[b as usize] {
                pdom[b as usize] = next;
                changed = true;
            }
        }
    }
    pdom
}

/// Control-dependence map: `cd[y]` = set of branch blocks `x` that `y` is control-dependent on.
fn control_dependence(body: &Body, reachable: &[bool]) -> Vec<BTreeSet<BlockIdx>> {
    let n = body.blocks.len();
    let pdom = compute_post_dominators(body, reachable);
    let mut cd = vec![BTreeSet::new(); n];
    for (x_idx, block) in body.blocks.iter().enumerate() {
        if !reachable[x_idx] {
            continue;
        }
        let x = x_idx as BlockIdx;
        let succs = block.term.successors();
        if succs.len() < 2 {
            continue;
        }
        for z in succs {
            if !reachable.get(z as usize).copied().unwrap_or(false) {
                continue;
            }
            // Every block `y` that post-dominates `z` but does not strictly post-dominate `x`
            // is control-dependent on `x`.
            for &y in &pdom[z as usize] {
                if (y as usize) < n && (y == x || !pdom[x_idx].contains(&y)) {
                    cd[y as usize].insert(x);
                }
            }
        }
    }
    cd
}

fn local_display(body: &Body, idx: LocalIdx) -> String {
    if let Some(decl) = body.locals.get(idx as usize)
        && let Some(name) = &decl.name
    {
        return name.clone();
    }
    if idx == RETURN { "return".to_string() } else { format!("_{idx}") }
}

fn place_display(body: &Body, place: &Place) -> String {
    let mut out = local_display(body, place.local);
    for proj in &place.proj {
        match proj {
            Proj::Field(i) => out.push_str(&format!(".{i}")),
            Proj::VariantField(v, i) => out.push_str(&format!("@{v}.{i}")),
            Proj::Deref => out = format!("*{out}"),
            Proj::Index(idx) => out.push_str(&format!("[{}]", local_display(body, *idx))),
        }
    }
    out
}

fn operand_display(body: &Body, op: &Operand, env: &Env) -> String {
    match op {
        Operand::Copy(p) => place_display(body, p),
        Operand::Move(p) => format!("move {}", place_display(body, p)),
        Operand::Const(c) => match c {
            Const::Int(v, _) => v.to_string(),
            Const::Float(bits, _) => format!("{:.3}", f64::from_bits(*bits)),
            Const::Bool(b) => b.to_string(),
            Const::Char(ch) => format!("{ch:?}"),
            Const::Str(s) => {
                if s.len() > 24 {
                    format!("{:?}...", &s[..24])
                } else {
                    format!("{s:?}")
                }
            }
            Const::Unit => "()".to_string(),
            Const::Fn(def, _) => env.fn_sig(*def).map_or_else(|| "fn".into(), |s| s.name.clone()),
            Const::Null(_) => "null".to_string(),
            _ => "const".to_string(),
        },
    }
}

fn callee_display(body: &Body, callee: &Callee, env: &Env) -> String {
    match callee {
        Callee::Fn(def, _) | Callee::TraitFn(def, _) => {
            env.fn_sig(*def).map_or_else(|| format!("fn#{:?}", def.index), |s| s.name.clone())
        }
        Callee::Glue(kind, ty) => format!("{kind:?}<{}>", env.display(ty, &body.generics)),
        Callee::Order(op, ty) => format!("{op:?}<{}>", env.display(ty, &body.generics)),
        Callee::Ptr(op) | Callee::Value(op) => format!("({})", operand_display(body, op, env)),
        Callee::ConstAssert(_) => "const_assert".to_string(),
    }
}

fn stmt_summary(body: &Body, stmt: &Stmt, env: &Env) -> Option<String> {
    match stmt {
        Stmt::Forget(local) => Some(format!("forget {}", local_display(body, *local))),
        Stmt::StorageDead(_) => None,
        Stmt::Assign(place, rv) => {
            if matches!(rv, Rvalue::Use(Operand::Const(Const::Unit)))
                && body.locals.get(place.local as usize).and_then(|l| l.name.as_ref()).is_none()
            {
                return None;
            }
            let lhs = place_display(body, place);
            let rhs = match rv {
                Rvalue::Use(op) => operand_display(body, op, env),
                Rvalue::Ref(p) => format!("&{}", place_display(body, p)),
                Rvalue::BinOp(op, a, b) => format!(
                    "{} {op:?} {}",
                    operand_display(body, a, env),
                    operand_display(body, b, env)
                ),
                Rvalue::UnOp(op, a) => format!("{op:?} {}", operand_display(body, a, env)),
                Rvalue::Cast(op, _, to) => {
                    format!(
                        "{} as {}",
                        operand_display(body, op, env),
                        env.display(to, &body.generics)
                    )
                }
                Rvalue::Unsize(op, _, to) => {
                    format!(
                        "unsize {} to {}",
                        operand_display(body, op, env),
                        env.display(to, &body.generics)
                    )
                }
                Rvalue::Aggregate { ty, variant, fields } => {
                    let ty_name = env.display(ty, &body.generics);
                    match variant {
                        Some(v) => {
                            let vname = match ty {
                                Ty::Adt(id, _) => env
                                    .adt(*id)
                                    .and_then(|a| match &a.kind {
                                        AdtKind::Enum(vs) => {
                                            vs.get(*v as usize).map(|x| x.name.as_str())
                                        }
                                        AdtKind::Struct(_) => None,
                                    })
                                    .unwrap_or("variant"),
                                _ => "variant",
                            };
                            format!("{ty_name}::{vname}({} fields)", fields.len())
                        }
                        None => format!("{ty_name} {{ {} fields }}", fields.len()),
                    }
                }
                Rvalue::Array(items) => format!("[{} items]", items.len()),
                Rvalue::Repeat(op, n) => format!("[{}; {n}]", operand_display(body, op, env)),
                Rvalue::Discriminant(p) => format!("discriminant({})", place_display(body, p)),
                Rvalue::Len(p) => format!("len({})", place_display(body, p)),
                Rvalue::DataPtr(op) => format!("data_ptr({})", operand_display(body, op, env)),
                Rvalue::MakeSlice { ptr, len } => format!(
                    "slice({}, {})",
                    operand_display(body, ptr, env),
                    operand_display(body, len, env)
                ),
                Rvalue::PtrOffset { ptr, offset, .. } => format!(
                    "ptr_offset({}, {})",
                    operand_display(body, ptr, env),
                    operand_display(body, offset, env)
                ),
                Rvalue::Atomic { op, ptr, .. } => {
                    format!("atomic_{op:?}({})", operand_display(body, ptr, env))
                }
                Rvalue::Int { op, .. } => format!("int_{op:?}(..)"),
                Rvalue::Simd { op, .. } => format!("simd_{op:?}(..)"),
                Rvalue::FrameAddress => "frame_address()".to_string(),
            };
            Some(format!("{lhs} = {rhs}"))
        }
    }
}

fn term_summary(body: &Body, term: &Term, env: &Env) -> String {
    match term {
        Term::Goto(target) => format!("goto bb{target}"),
        Term::Switch { value, cases, default } => {
            if cases.len() == 1 && cases[0].0 == 0 {
                format!(
                    "if {} -> bb{} else bb{}",
                    operand_display(body, value, env),
                    default,
                    cases[0].1
                )
            } else {
                format!(
                    "switch {} ({} cases, default bb{default})",
                    operand_display(body, value, env),
                    cases.len()
                )
            }
        }
        Term::Return => "return".to_string(),
        Term::Unreachable => "unreachable".to_string(),
        Term::Call { callee, args, dest, target } => {
            let name = callee_display(body, callee, env);
            let args_s: Vec<String> = args.iter().map(|a| operand_display(body, a, env)).collect();
            let call = format!("{} = {name}({})", place_display(body, dest), args_s.join(", "));
            match target {
                Some(next) => format!("{call} -> bb{next}"),
                None => format!("{call} -> !"),
            }
        }
        Term::Drop { place, target } => {
            format!("drop {} -> bb{target}", place_display(body, place))
        }
    }
}

/// Extract structured control-flow graph, locals, and ownership timeline for one MIR body.
pub fn function_flow(body: &Body, symbol_id: &str, qualified: &str, env: &Env) -> FunctionFlow {
    let reachable = reachable_blocks(body);
    let dom = compute_dominators(body, &reachable);
    let line_of = |offset: u32| body.lines.line_of(offset);

    let mut loop_headers = BTreeSet::new();
    for (idx, block) in body.blocks.iter().enumerate() {
        if !reachable[idx] {
            continue;
        }
        block.term.for_each_successor(|succ| {
            if dom[idx].contains(&succ) {
                loop_headers.insert(succ);
            }
        });
    }

    let locals: Vec<LocalInfo> = body
        .locals
        .iter()
        .enumerate()
        .map(|(i, decl)| LocalInfo {
            index: i as u32,
            name: local_display(body, i as LocalIdx),
            ty: env.display(&decl.ty, &body.generics),
            is_arg: i > 0 && (i as u32) <= body.arg_count,
            needs_drop: needs_drop(&decl.ty, env),
            line: line_of(decl.span.0),
            span: decl.span,
        })
        .collect();

    let mut blocks = Vec::new();
    let mut edges = Vec::new();
    let mut ownership = Vec::new();
    let mut created_locals: HashSet<LocalIdx> = HashSet::new();

    for i in 1..=body.arg_count {
        if let Some(decl) = body.locals.get(i as usize) {
            created_locals.insert(i);
            ownership.push(OwnershipEvent {
                local: i,
                name: local_display(body, i),
                ty: env.display(&decl.ty, &body.generics),
                kind: OwnershipKind::Created,
                line: line_of(decl.span.0),
                span: decl.span,
                block: 0,
            });
        }
    }

    for (idx, block) in body.blocks.iter().enumerate() {
        if !reachable[idx] {
            continue;
        }
        let b = idx as BlockIdx;
        let mut min_line = u32::MAX;
        let mut max_line = 0u32;
        let mut note_span = |sp: Span| {
            let l = line_of(sp.0);
            if l > 0 {
                min_line = min_line.min(l);
                max_line = max_line.max(l);
            }
        };
        let mut summary = Vec::new();
        for (stmt, &span) in block.stmts.iter().zip(&block.spans) {
            note_span(span);
            if summary.len() < 10
                && let Some(line) = stmt_summary(body, stmt, env)
            {
                summary.push(line);
            }
            record_stmt_ownership(body, b, stmt, span, env, &mut created_locals, &mut ownership);
        }
        note_span(block.term_span);
        record_term_ownership(
            body,
            b,
            &block.term,
            block.term_span,
            env,
            &mut created_locals,
            &mut ownership,
        );

        let mut calls = Vec::new();
        if let Term::Call { callee, .. } = &block.term {
            calls.push(callee_display(body, callee, env));
        }

        let is_cleanup = matches!(&block.term, Term::Drop { .. }) && block.stmts.is_empty();
        let is_diverging =
            matches!(&block.term, Term::Unreachable | Term::Call { target: None, .. });

        blocks.push(CfgBlock {
            id: b,
            start_line: if min_line == u32::MAX { line_of(body.span.0) } else { min_line },
            end_line: if max_line == 0 { line_of(body.span.0) } else { max_line },
            summary,
            terminator: term_summary(body, &block.term, env),
            is_loop_header: loop_headers.contains(&b),
            is_cleanup,
            is_diverging,
            calls,
        });

        let edge_kind = |target: BlockIdx, normal: CfgEdgeKind| {
            if dom[idx].contains(&target) { CfgEdgeKind::LoopBack } else { normal }
        };
        match &block.term {
            Term::Goto(target) => {
                if reachable.get(*target as usize).copied().unwrap_or(false) {
                    edges.push(CfgEdge {
                        from: b,
                        to: *target,
                        kind: edge_kind(*target, CfgEdgeKind::Fallthrough),
                        label: String::new(),
                    });
                }
            }
            Term::Switch { cases, default, .. } => {
                let bool_like = cases.len() == 1 && cases[0].0 == 0;
                for &(val, target) in cases {
                    if !reachable.get(target as usize).copied().unwrap_or(false) {
                        continue;
                    }
                    let (kind, label) = if bool_like {
                        (edge_kind(target, CfgEdgeKind::BranchFalse), "false".to_string())
                    } else {
                        (edge_kind(target, CfgEdgeKind::SwitchCase), format!("case {val}"))
                    };
                    edges.push(CfgEdge { from: b, to: target, kind, label });
                }
                if reachable.get(*default as usize).copied().unwrap_or(false) {
                    let (kind, label) = if bool_like {
                        (edge_kind(*default, CfgEdgeKind::BranchTrue), "true".to_string())
                    } else {
                        (edge_kind(*default, CfgEdgeKind::SwitchCase), "default".to_string())
                    };
                    edges.push(CfgEdge { from: b, to: *default, kind, label });
                }
            }
            Term::Call { target: Some(target), .. } => {
                if reachable.get(*target as usize).copied().unwrap_or(false) {
                    edges.push(CfgEdge {
                        from: b,
                        to: *target,
                        kind: edge_kind(*target, CfgEdgeKind::Fallthrough),
                        label: String::new(),
                    });
                }
            }
            Term::Drop { target, .. } => {
                if reachable.get(*target as usize).copied().unwrap_or(false) {
                    edges.push(CfgEdge {
                        from: b,
                        to: *target,
                        kind: edge_kind(*target, CfgEdgeKind::DropCleanup),
                        label: "drop".to_string(),
                    });
                }
            }
            Term::Return | Term::Unreachable | Term::Call { target: None, .. } => {}
        }
    }

    FunctionFlow {
        symbol_id: symbol_id.to_string(),
        qualified: qualified.to_string(),
        file: body.lines.file.clone(),
        start_line: line_of(body.span.0),
        end_line: line_of(body.span.1),
        locals,
        local_occurrences: Vec::new(),
        blocks,
        edges,
        ownership,
    }
}

fn interesting_local(body: &Body, local: LocalIdx, env: &Env) -> bool {
    let Some(decl) = body.locals.get(local as usize) else { return false };
    decl.name.is_some() || needs_drop(&decl.ty, env)
}

fn push_ownership(
    body: &Body,
    block: BlockIdx,
    local: LocalIdx,
    kind: OwnershipKind,
    span: Span,
    env: &Env,
    out: &mut Vec<OwnershipEvent>,
) {
    let Some(decl) = body.locals.get(local as usize) else { return };
    out.push(OwnershipEvent {
        local,
        name: local_display(body, local),
        ty: env.display(&decl.ty, &body.generics),
        kind,
        line: body.lines.line_of(span.0),
        span,
        block,
    });
}

fn record_operand_moves(
    body: &Body,
    block: BlockIdx,
    op: &Operand,
    span: Span,
    env: &Env,
    out: &mut Vec<OwnershipEvent>,
) {
    if let Operand::Move(place) = op
        && interesting_local(body, place.local, env)
    {
        push_ownership(body, block, place.local, OwnershipKind::Moved, span, env, out);
    }
}

fn record_stmt_ownership(
    body: &Body,
    block: BlockIdx,
    stmt: &Stmt,
    span: Span,
    env: &Env,
    created: &mut HashSet<LocalIdx>,
    out: &mut Vec<OwnershipEvent>,
) {
    match stmt {
        Stmt::Forget(local) => {
            if interesting_local(body, *local, env) {
                push_ownership(body, block, *local, OwnershipKind::Moved, span, env, out);
            }
        }
        Stmt::StorageDead(_) => {}
        Stmt::Assign(place, rv) => {
            for_each_rvalue_operand(rv, |op| record_operand_moves(body, block, op, span, env, out));
            if interesting_local(body, place.local, env) {
                let kind = if place.proj.is_empty() && created.insert(place.local) {
                    OwnershipKind::Created
                } else {
                    OwnershipKind::Mutated
                };
                push_ownership(body, block, place.local, kind, span, env, out);
            }
        }
    }
}

fn record_term_ownership(
    body: &Body,
    block: BlockIdx,
    term: &Term,
    span: Span,
    env: &Env,
    created: &mut HashSet<LocalIdx>,
    out: &mut Vec<OwnershipEvent>,
) {
    match term {
        Term::Call { callee, args, dest, .. } => {
            for arg in args {
                record_operand_moves(body, block, arg, span, env, out);
            }
            let is_clone = matches!(callee, Callee::Glue(Glue::Clone, _))
                || matches!(callee, Callee::Fn(def, _) | Callee::TraitFn(def, _) if env.fn_sig(*def).is_some_and(|s| s.name == "clone"));
            if is_clone && interesting_local(body, dest.local, env) {
                push_ownership(body, block, dest.local, OwnershipKind::Cloned, span, env, out);
                created.insert(dest.local);
            } else if interesting_local(body, dest.local, env) {
                let kind = if dest.proj.is_empty() && created.insert(dest.local) {
                    OwnershipKind::Created
                } else {
                    OwnershipKind::Mutated
                };
                push_ownership(body, block, dest.local, kind, span, env, out);
            }
        }
        Term::Drop { place, .. } => {
            if let Some(decl) = body.locals.get(place.local as usize)
                && needs_drop(&decl.ty, env)
            {
                push_ownership(body, block, place.local, OwnershipKind::Dropped, span, env, out);
            }
        }
        Term::Switch { value, .. } => record_operand_moves(body, block, value, span, env, out),
        Term::Goto(_) | Term::Return | Term::Unreachable => {}
    }
}

pub fn for_each_rvalue_operand<'a>(rv: &'a Rvalue, mut f: impl FnMut(&'a Operand)) {
    match rv {
        Rvalue::Use(op)
        | Rvalue::UnOp(_, op)
        | Rvalue::Cast(op, _, _)
        | Rvalue::DataPtr(op)
        | Rvalue::Repeat(op, _)
        | Rvalue::Unsize(op, ..) => f(op),
        Rvalue::BinOp(_, a, b)
        | Rvalue::MakeSlice { ptr: a, len: b }
        | Rvalue::PtrOffset { ptr: a, offset: b, .. } => {
            f(a);
            f(b);
        }
        Rvalue::Aggregate { fields, .. }
        | Rvalue::Array(fields)
        | Rvalue::Int { args: fields, .. }
        | Rvalue::Simd { args: fields, .. } => {
            for op in fields {
                f(op);
            }
        }
        Rvalue::Atomic { ptr, args, .. } => {
            f(ptr);
            for op in args {
                f(op);
            }
        }
        Rvalue::Ref(_) | Rvalue::Discriminant(_) | Rvalue::Len(_) | Rvalue::FrameAddress => {}
    }
}

fn place_locals(place: &Place, out: &mut Vec<LocalIdx>) {
    out.push(place.local);
    for proj in &place.proj {
        if let Proj::Index(idx) = proj {
            out.push(*idx);
        }
    }
}

fn operand_locals(op: &Operand, out: &mut Vec<LocalIdx>) {
    if let Operand::Copy(p) | Operand::Move(p) = op {
        place_locals(p, out);
    }
}

struct StmtInfo {
    block: BlockIdx,
    span: Span,
    defs: Vec<LocalIdx>,
    may_write: Vec<LocalIdx>,
    uses: Vec<LocalIdx>,
    is_move_of: Vec<LocalIdx>,
    is_drop_of: Option<LocalIdx>,
}

/// Slice a named variable at its declaration.
pub fn slice_at(
    body: &Body,
    symbol_id: &str,
    offset: u32,
    direction: SliceDirection,
    env: &Env,
) -> Option<SliceResult> {
    let (index, local) =
        body.locals.iter().enumerate().find(|(_, decl)| {
            decl.name.is_some() && decl.span.0 <= offset && offset < decl.span.1
        })?;
    slice_local(body, symbol_id, index as LocalIdx, local.span, true, direction, env)
}

/// Slice a specific variable occurrence, resolved by the source checker.
pub fn slice_local(
    body: &Body,
    symbol_id: &str,
    target_local: LocalIdx,
    occurrence: Span,
    declaration: bool,
    direction: SliceDirection,
    env: &Env,
) -> Option<SliceResult> {
    if body.blocks.is_empty() {
        return None;
    }
    let reachable = reachable_blocks(body);
    let cd = control_dependence(body, &reachable);

    // Track possible targets for simple local borrows and copies of references.
    // Unknown calls and projected borrows remain an intraprocedural approximation.
    let mut aliases: HashMap<LocalIdx, BTreeSet<LocalIdx>> = HashMap::new();
    let mut copies = Vec::new();
    for (_, block) in body.blocks.iter().enumerate().filter(|(index, _)| reachable[*index]) {
        for stmt in &block.stmts {
            let Stmt::Assign(place, value) = stmt else { continue };
            if !place.proj.is_empty() {
                continue;
            }
            match value {
                Rvalue::Ref(source) => {
                    aliases.entry(place.local).or_default().insert(source.local);
                    copies.push((place.local, source.local));
                }
                Rvalue::Use(Operand::Copy(source) | Operand::Move(source))
                    if source.proj.is_empty()
                        && matches!(body.locals[place.local as usize].ty, Ty::Ref(..)) =>
                {
                    copies.push((place.local, source.local));
                }
                _ => {}
            }
        }
    }
    loop {
        let mut changed = false;
        for &(destination, source) in &copies {
            let Some(targets) = aliases.get(&source).cloned() else { continue };
            let current = aliases.entry(destination).or_default();
            let before = current.len();
            current.extend(targets);
            changed |= current.len() != before;
        }
        if !changed {
            break;
        }
    }

    let mut infos: Vec<StmtInfo> = Vec::new();
    for index in 1..=body.arg_count {
        infos.push(StmtInfo {
            block: 0,
            span: body.locals[index as usize].span,
            defs: vec![index],
            may_write: Vec::new(),
            uses: Vec::new(),
            is_move_of: Vec::new(),
            is_drop_of: None,
        });
    }
    let mut block_term_id: HashMap<BlockIdx, usize> = HashMap::new();

    for (b_idx, block) in body.blocks.iter().enumerate() {
        if !reachable[b_idx] {
            continue;
        }
        let b = b_idx as BlockIdx;
        for (stmt, &span) in block.stmts.iter().zip(&block.spans) {
            let mut defs = Vec::new();
            let mut may_write = Vec::new();
            let mut uses = Vec::new();
            let mut moves = Vec::new();
            match stmt {
                Stmt::StorageDead(_) => {}
                Stmt::Forget(l) => {
                    defs.push(*l);
                    uses.push(*l);
                    moves.push(*l);
                }
                Stmt::Assign(place, rv) => {
                    if place.proj.is_empty() {
                        defs.push(place.local);
                    } else {
                        may_write.push(place.local);
                        may_write.extend(aliases.get(&place.local).into_iter().flatten().copied());
                        place_locals(place, &mut uses);
                    }
                    match rv {
                        Rvalue::Ref(p) | Rvalue::Discriminant(p) | Rvalue::Len(p) => {
                            place_locals(p, &mut uses);
                        }
                        _ => for_each_rvalue_operand(rv, |op| {
                            operand_locals(op, &mut uses);
                            if let Operand::Move(p) = op {
                                moves.push(p.local);
                            }
                        }),
                    }
                }
            }
            infos.push(StmtInfo {
                block: b,
                span,
                defs,
                may_write,
                uses,
                is_move_of: moves,
                is_drop_of: None,
            });
        }
        // Terminator
        let mut defs = Vec::new();
        let mut may_write = Vec::new();
        let mut uses = Vec::new();
        let mut moves = Vec::new();
        let mut is_drop_of = None;
        match &block.term {
            Term::Switch { value, .. } => {
                operand_locals(value, &mut uses);
                if let Operand::Move(p) = value {
                    moves.push(p.local);
                }
            }
            Term::Call { callee, args, dest, .. } => {
                if dest.proj.is_empty() {
                    defs.push(dest.local);
                } else {
                    may_write.push(dest.local);
                    may_write.extend(aliases.get(&dest.local).into_iter().flatten().copied());
                    place_locals(dest, &mut uses);
                }
                if let Callee::Ptr(op) | Callee::Value(op) = callee {
                    operand_locals(op, &mut uses);
                }
                for arg in args {
                    operand_locals(arg, &mut uses);
                    if let Operand::Move(p) = arg {
                        moves.push(p.local);
                    }
                    // Passing `&mut x` (via alias) may mutate `x` as well as read it.
                    if let Operand::Copy(p) | Operand::Move(p) = arg
                        && let Some(targets) = aliases.get(&p.local)
                        && matches!(
                            body.locals.get(p.local as usize).map(|d| &d.ty),
                            Some(Ty::Ref(_, true))
                        )
                    {
                        may_write.extend(targets);
                        uses.extend(targets);
                    }
                }
            }
            Term::Drop { place, .. } => {
                place_locals(place, &mut uses);
                if body.locals.get(place.local as usize).is_some_and(|d| needs_drop(&d.ty, env)) {
                    is_drop_of = Some(place.local);
                }
            }
            Term::Return => {
                uses.push(RETURN);
            }
            Term::Goto(_) | Term::Unreachable => {}
        }
        let id = infos.len();
        block_term_id.insert(b, id);
        infos.push(StmtInfo {
            block: b,
            span: block.term_span,
            defs,
            may_write,
            uses,
            is_move_of: moves,
            is_drop_of,
        });
    }

    let mut candidates: Vec<_> = infos
        .iter()
        .enumerate()
        .filter(|(_, info)| {
            info.span.0 <= occurrence.0
                && occurrence.1 <= info.span.1
                && if declaration {
                    info.defs.contains(&target_local)
                } else {
                    info.uses.contains(&target_local)
                        || info.defs.contains(&target_local)
                        || info.may_write.contains(&target_local)
                }
        })
        .collect();
    if candidates.is_empty() && declaration {
        // Lowering can give the initializer its own span, excluding the binding.
        candidates = infos
            .iter()
            .enumerate()
            .filter(|(_, info)| info.defs.contains(&target_local) && info.span.0 >= occurrence.0)
            .collect();
        candidates.sort_by_key(|(_, info)| info.span.0);
        candidates.truncate(1);
    }
    let shortest = candidates.iter().map(|(_, info)| info.span.1 - info.span.0).min()?;
    let seeds: Vec<_> = candidates
        .into_iter()
        .filter(|(_, info)| info.span.1 - info.span.0 == shortest)
        .map(|(id, _)| id)
        .collect();
    let (inputs, outputs) = reaching_dependencies(body, &infos, &reachable);

    let mut included: HashSet<usize> = HashSet::new();

    if matches!(direction, SliceDirection::Backward | SliceDirection::Both) {
        let mut work: VecDeque<usize> = seeds.iter().copied().collect();
        let mut seen: HashSet<usize> = seeds.iter().copied().collect();
        while let Some(id) = work.pop_front() {
            included.insert(id);
            let info = &infos[id];
            for &def in &inputs[id] {
                if seen.insert(def) {
                    work.push_back(def);
                }
            }
            for &ctrl_b in &cd[info.block as usize] {
                if let Some(&term_id) = block_term_id.get(&ctrl_b)
                    && seen.insert(term_id)
                {
                    work.push_back(term_id);
                }
            }
        }
    }

    if matches!(direction, SliceDirection::Forward | SliceDirection::Both) {
        let mut work: VecDeque<usize> = seeds.iter().copied().collect();
        let mut seen: HashSet<usize> = seeds.iter().copied().collect();
        while let Some(id) = work.pop_front() {
            included.insert(id);
            let info = &infos[id];
            for &usage in &outputs[id] {
                if seen.insert(usage) {
                    work.push_back(usage);
                }
            }
            // If this is a branch terminator, include statements in blocks control-dependent on it.
            let b = info.block;
            if block_term_id.get(&b).copied() == Some(id) {
                for (other_id, other) in infos.iter().enumerate() {
                    if cd[other.block as usize].contains(&b) && seen.insert(other_id) {
                        work.push_back(other_id);
                    }
                }
            }
        }
    }

    let make_span = |sp: Span| -> Option<SourceSpan> {
        if sp == (0, 0) || sp.1 <= sp.0 {
            return None;
        }
        Some(SourceSpan {
            file: body.lines.file.clone(),
            start_byte: sp.0,
            end_byte: sp.1,
            start_line: body.lines.line_of(sp.0),
            end_line: body.lines.line_of(sp.1),
        })
    };

    let mut focus_spans = Vec::new();
    let mut move_spans = Vec::new();
    let mut drop_spans = Vec::new();
    let mut blocks = BTreeSet::new();

    if let Some(decl) = body.locals.get(target_local as usize)
        && let Some(sp) = make_span(decl.span)
    {
        focus_spans.push(sp);
    }

    for &id in &included {
        let info = &infos[id];
        blocks.insert(info.block);
        if let Some(sp) = make_span(info.span) {
            focus_spans.push(sp.clone());
            if info.is_move_of.contains(&target_local) {
                move_spans.push(sp.clone());
            }
            if info.is_drop_of == Some(target_local) {
                drop_spans.push(sp);
            }
        }
    }

    dedup_spans(&mut focus_spans);
    dedup_spans(&mut move_spans);
    dedup_spans(&mut drop_spans);

    Some(SliceResult {
        symbol_id: symbol_id.to_string(),
        file: body.lines.file.clone(),
        target_local,
        target_name: local_display(body, target_local),
        direction,
        focus_spans,
        move_spans,
        drop_spans,
        blocks: blocks.into_iter().collect(),
    })
}

/// Build def-use edges with a forward, may-reach fixed point. Each direct write
/// replaces earlier definitions of that local along the same path.
fn reaching_dependencies(
    body: &Body,
    infos: &[StmtInfo],
    reachable: &[bool],
) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
    type Definitions = BTreeMap<LocalIdx, BTreeSet<usize>>;
    let predecessors = predecessors(body, reachable);
    let mut statements = vec![Vec::new(); body.blocks.len()];
    for (id, info) in infos.iter().enumerate() {
        statements[info.block as usize].push(id);
    }
    let mut at_exit = vec![Definitions::new(); body.blocks.len()];
    let entry = |block: usize, exits: &[Definitions]| {
        let mut defs = Definitions::new();
        for &pred in &predecessors[block] {
            for (&local, definitions) in &exits[pred as usize] {
                defs.entry(local).or_default().extend(definitions);
            }
        }
        defs
    };
    let transfer = |defs: &mut Definitions, id: usize| {
        for &local in &infos[id].defs {
            defs.insert(local, BTreeSet::from([id]));
        }
        for &local in &infos[id].may_write {
            defs.entry(local).or_default().insert(id);
        }
    };
    loop {
        let mut changed = false;
        for (block, ids) in statements.iter().enumerate() {
            let mut reaching = entry(block, &at_exit);
            for &id in ids {
                transfer(&mut reaching, id);
            }
            if reaching != at_exit[block] {
                at_exit[block] = reaching;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut inputs = vec![Vec::new(); infos.len()];
    let mut outputs = vec![Vec::new(); infos.len()];
    for (block, ids) in statements.iter().enumerate() {
        let mut reaching = entry(block, &at_exit);
        for &id in ids {
            let defs: BTreeSet<_> = infos[id]
                .uses
                .iter()
                .flat_map(|local| reaching.get(local).into_iter().flatten().copied())
                .collect();
            for def in defs {
                inputs[id].push(def);
                outputs[def].push(id);
            }
            transfer(&mut reaching, id);
        }
    }
    (inputs, outputs)
}

fn dedup_spans(spans: &mut Vec<SourceSpan>) {
    spans.sort_by_key(|s| (s.start_byte, s.end_byte));
    spans.dedup_by(|a, b| a.start_byte == b.start_byte && a.end_byte == b.end_byte);
}

/// Summary of `Result` / `Option` error flow inside a single MIR body.
#[derive(Debug, Default, Clone)]
pub struct BodyErrorSummary {
    /// If the function returns `Result<_, E>` or `Option<_>`, the formatted error type.
    pub return_error_type: Option<String>,
    /// Lines where `Err(...)` or `None` is constructed directly.
    pub constructs: Vec<(String, u32)>,
    /// Callees whose fallible result is propagated out (early return / `?` pattern).
    pub propagates: Vec<(DefId, String, u32)>,
    /// Callees whose fallible result is matched/handled locally.
    pub handles: Vec<(DefId, String, u32)>,
    pub discards: Vec<(DefId, String, u32)>,
    pub unresolved: Vec<(DefId, String, u32)>,
}

/// Classify a type as fallible (`Result<T, E>` or `Option<T>`), returning its error type label.
pub fn fallible_error_type(ty: &Ty, generics: &[String], env: &Env) -> Option<String> {
    let Ty::Adt(id, args) = ty else { return None };
    let adt = env.adt(*id)?;
    if adt.package != "core" {
        return None;
    }
    match adt.name.as_str() {
        "Result" if args.len() == 2 => Some(env.display(&args[1], generics)),
        "Option" if args.len() == 1 => Some("None".to_string()),
        _ => None,
    }
}

/// Inspect `Result` / `Option` construction, `?` propagation, and local handling inside `body`.
///
/// `try_spans` are the `?` expressions of the file and `for_spans` its `for` loops. The
/// `Err(..)` or `None` that a `?` returns is not a failure the function constructs, and the
/// `Option` a `for` loop takes from its iterator's `next` is not an error the function handles.
pub fn body_error_events(
    body: &Body,
    env: &Env,
    try_spans: &BTreeSet<Span>,
    for_spans: &BTreeSet<Span>,
) -> BodyErrorSummary {
    let mut out = BodyErrorSummary::default();
    if let Some(ret) = body.locals.first() {
        out.return_error_type = fallible_error_type(&ret.ty, &body.generics, env);
    }
    let reachable = reachable_blocks(body);
    let line_of = |offset: u32| body.lines.line_of(offset);

    // Collect explicit failure construction sites.
    for (idx, block) in body.blocks.iter().enumerate() {
        if !reachable[idx] {
            continue;
        }
        for (stmt, &span) in block.stmts.iter().zip(&block.spans) {
            if let Stmt::Assign(_, Rvalue::Aggregate { ty, variant: Some(1), .. }) = stmt
                && !try_spans.contains(&span)
                && let Some(err_ty) = fallible_error_type(ty, &body.generics, env)
            {
                let line = line_of(span.0);
                out.constructs.push((err_ty, line));
            }
        }
    }

    // Track fallible calls and classify whether their result is propagated or handled.
    for (idx, block) in body.blocks.iter().enumerate() {
        if !reachable[idx] {
            continue;
        }
        let Term::Call { callee, dest, target, .. } = &block.term else { continue };
        let (Callee::Fn(def, _) | Callee::TraitFn(def, _)) = callee else { continue };
        if for_spans.contains(&block.term_span) {
            continue;
        }
        let Some(dest_decl) = body.locals.get(dest.local as usize) else { continue };
        let Some(err_ty) = fallible_error_type(&dest_decl.ty, &body.generics, env) else {
            continue;
        };
        let line = line_of(block.term_span.0);
        let events = if !dest.proj.is_empty() {
            &mut out.unresolved
        } else {
            match fallible_use(body, *target, dest.local, try_spans) {
                FallibleUse::Propagates => &mut out.propagates,
                FallibleUse::Handles => &mut out.handles,
                FallibleUse::Discards => &mut out.discards,
                FallibleUse::Unresolved => &mut out.unresolved,
            }
        };
        events.push((*def, err_ty, line));
    }

    out
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum FallibleUse {
    Discards,
    Handles,
    Unresolved,
    Propagates,
}

/// Follow full-value assignments from a call's continuation. Stop at writes that
/// overwrite the value and leave uses such as passing it into another call unresolved.
fn fallible_use(
    body: &Body,
    start: Option<BlockIdx>,
    local: LocalIdx,
    try_spans: &BTreeSet<Span>,
) -> FallibleUse {
    let mut result = FallibleUse::Discards;
    let Some(start) = start else { return FallibleUse::Unresolved };
    let mut queue = VecDeque::from([(start, local)]);
    let mut visited = HashSet::new();
    while let Some((index, local)) = queue.pop_front() {
        if !visited.insert((index, local)) {
            continue;
        }
        let block = &body.blocks[index as usize];
        let mut tracked = BTreeSet::from([local]);
        let mut discr = BTreeSet::new();
        for stmt in &block.stmts {
            let Stmt::Assign(dest, value) = stmt else { continue };
            let full_copy = matches!(value, Rvalue::Use(Operand::Copy(src) | Operand::Move(src))
                if src.proj.is_empty() && tracked.contains(&src.local) && dest.proj.is_empty());
            let check = matches!(value, Rvalue::Discriminant(src)
                if src.proj.is_empty() && tracked.contains(&src.local) && dest.proj.is_empty());
            if !full_copy && !check {
                let mut uses = matches!(value, Rvalue::Ref(src) | Rvalue::Discriminant(src) | Rvalue::Len(src)
                    if tracked.contains(&src.local));
                for_each_rvalue_operand(value, |operand| {
                    uses |= matches!(operand, Operand::Copy(src) | Operand::Move(src) if tracked.contains(&src.local));
                });
                if uses {
                    result = result.max(FallibleUse::Unresolved);
                }
            }
            if dest.proj.is_empty() {
                tracked.remove(&dest.local);
                discr.remove(&dest.local);
            }
            if full_copy {
                tracked.insert(dest.local);
            }
            if check {
                discr.insert(dest.local);
            }
        }
        match &block.term {
            Term::Return if tracked.contains(&RETURN) => return FallibleUse::Propagates,
            Term::Switch { value: Operand::Copy(p) | Operand::Move(p), .. }
                if discr.contains(&p.local) =>
            {
                if try_spans.contains(&block.term_span) {
                    return FallibleUse::Propagates;
                }
                result = result.max(FallibleUse::Handles);
                // The caller branches on the value here. Further computation with
                // either payload would require following the individual variant.
                continue;
            }
            Term::Call { args, dest, .. } => {
                if args.iter().any(|arg| matches!(arg, Operand::Copy(p) | Operand::Move(p) if tracked.contains(&p.local))) {
                    result = result.max(FallibleUse::Unresolved);
                }
                if dest.proj.is_empty() {
                    tracked.remove(&dest.local);
                }
            }
            _ => {}
        }
        block.term.for_each_successor(|succ| {
            queue.extend(tracked.iter().map(|&local| (succ, local)));
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::{Block, Lines, LocalDecl};
    use ebe_sema::hir::BinOp;
    use ebe_sema::ty::{FileId, IntTy};

    fn sample_loop_body() -> Body {
        // fn sum(n: i64) -> i64 { let mut acc = 0; let mut i = 0; while i < n { acc += i; i += 1; } acc }
        let i64_ty = Ty::Int(IntTy::I64);
        let locals = vec![
            LocalDecl { ty: i64_ty.clone(), name: None, span: (0, 10) }, // 0: return
            LocalDecl { ty: i64_ty.clone(), name: Some("n".into()), span: (7, 8) }, // 1: n
            LocalDecl { ty: i64_ty.clone(), name: Some("acc".into()), span: (20, 23) }, // 2: acc
            LocalDecl { ty: i64_ty.clone(), name: Some("i".into()), span: (35, 36) }, // 3: i
            LocalDecl { ty: Ty::Bool, name: None, span: (45, 50) },      // 4: cond
        ];
        let b0 = Block {
            stmts: vec![
                Stmt::Assign(
                    Place::local(2),
                    Rvalue::Use(Operand::Const(Const::Int(0, i64_ty.clone()))),
                ),
                Stmt::Assign(
                    Place::local(3),
                    Rvalue::Use(Operand::Const(Const::Int(0, i64_ty.clone()))),
                ),
            ],
            spans: vec![(15, 28), (30, 42)],
            term: Term::Goto(1),
            term_span: (42, 43),
        };
        let b1 = Block {
            stmts: vec![Stmt::Assign(
                Place::local(4),
                Rvalue::BinOp(
                    BinOp::Lt,
                    Operand::Copy(Place::local(3)),
                    Operand::Copy(Place::local(1)),
                ),
            )],
            spans: vec![(45, 50)],
            term: Term::Switch {
                value: Operand::Copy(Place::local(4)),
                cases: vec![(0, 3)],
                default: 2,
            },
            term_span: (45, 52),
        };
        let b2 = Block {
            stmts: vec![
                Stmt::Assign(
                    Place::local(2),
                    Rvalue::BinOp(
                        BinOp::Add,
                        Operand::Copy(Place::local(2)),
                        Operand::Copy(Place::local(3)),
                    ),
                ),
                Stmt::Assign(
                    Place::local(3),
                    Rvalue::BinOp(
                        BinOp::Add,
                        Operand::Copy(Place::local(3)),
                        Operand::Const(Const::Int(1, i64_ty.clone())),
                    ),
                ),
            ],
            spans: vec![(55, 65), (68, 76)],
            term: Term::Goto(1),
            term_span: (76, 77),
        };
        let b3 = Block {
            stmts: vec![Stmt::Assign(
                Place::local(RETURN),
                Rvalue::Use(Operand::Copy(Place::local(2))),
            )],
            spans: vec![(80, 85)],
            term: Term::Return,
            term_span: (80, 86),
        };
        Body {
            def: DefId { file: FileId(0), index: 0 },
            name: "sum".to_string(),
            generics: Vec::new(),
            locals,
            arg_count: 1,
            blocks: vec![b0, b1, b2, b3],
            span: (0, 90),
            projections: false,
            lines: Lines {
                file: "src/main.ebe".into(),
                first_line: 1,
                starts: vec![0, 15, 30, 45, 55, 68, 80],
            },
            c_abi: false,
            refs_may_leave: false,
            const_asserts: false,
        }
    }

    #[test]
    fn loop_flow_and_cyclomatic_complexity() {
        let env = Env::default();
        let body = sample_loop_body();
        assert_eq!(cyclomatic_complexity(&body), 2);
        let flow = function_flow(&body, "main::sum#0", "sum", &env);
        assert_eq!(flow.blocks.len(), 4);
        assert!(flow.blocks[1].is_loop_header);
        assert!(
            flow.edges.iter().any(|e| e.from == 2 && e.to == 1 && e.kind == CfgEdgeKind::LoopBack)
        );
        assert!(flow.ownership.iter().any(|o| o.name == "acc" && o.kind == OwnershipKind::Created));
        assert!(flow.ownership.iter().any(|o| o.name == "acc" && o.kind == OwnershipKind::Mutated));
    }

    /// A body of blocks with no statements: block `i` ends in `terms[i]`.
    fn body_of(terms: Vec<Term>) -> Body {
        let mut body = sample_loop_body();
        body.blocks = terms
            .into_iter()
            .map(|term| Block { stmts: Vec::new(), spans: Vec::new(), term, term_span: (0, 0) })
            .collect();
        body
    }

    fn branch(no: BlockIdx, yes: BlockIdx) -> Term {
        Term::Switch {
            value: Operand::Const(Const::Bool(true)),
            cases: vec![(0, no)],
            default: yes,
        }
    }

    #[test]
    fn early_returns_and_question_marks_do_not_lower_the_complexity() {
        // fn guards(n) { if n == 1 { return 10; } if n == 2 { return 20; } if n == 3 { return 30; } 0 }
        let guards = body_of(vec![
            branch(2, 1),
            Term::Return,
            branch(4, 3),
            Term::Return,
            branch(6, 5),
            Term::Return,
            Term::Return,
        ]);
        assert_eq!(cyclomatic_complexity(&guards), 4);
        // the same three decisions, each branch coming back to one way out
        let chain = body_of(vec![
            branch(2, 1),
            Term::Goto(2),
            branch(4, 3),
            Term::Goto(4),
            branch(6, 5),
            Term::Goto(6),
            Term::Return,
        ]);
        assert_eq!(cyclomatic_complexity(&chain), 4);
        // fn tries(n) { let a = parse(n)?; let b = parse(a - 1)?; Ok(a + b) }: each `?` leaves on failure
        let call = |target| Term::Call {
            callee: Callee::Fn(DefId { file: FileId(0), index: 1 }, Vec::new()),
            args: Vec::new(),
            dest: Place::local(RETURN),
            target: Some(target),
        };
        let tries = body_of(vec![
            call(1),
            branch(3, 2),
            Term::Return,
            call(4),
            branch(6, 5),
            Term::Return,
            Term::Return,
        ]);
        assert_eq!(cyclomatic_complexity(&tries), 3);
        // a call that does not return leaves the function as a `return` does
        let diverges = Term::Call {
            callee: Callee::Fn(DefId { file: FileId(0), index: 2 }, Vec::new()),
            args: Vec::new(),
            dest: Place::local(RETURN),
            target: None,
        };
        assert_eq!(cyclomatic_complexity(&body_of(vec![branch(2, 1), diverges, Term::Return])), 2);
        assert_eq!(cyclomatic_complexity(&body_of(vec![Term::Return])), 1);
        assert_eq!(cyclomatic_complexity(&body_of(Vec::new())), 1);
    }

    #[test]
    fn backward_slice_includes_loop_condition_and_counter() {
        let env = Env::default();
        let body = sample_loop_body();
        // The return use sees both initialization and the loop-carried definition.
        let slice =
            slice_local(&body, "main::sum#0", 2, (82, 83), false, SliceDirection::Backward, &env)
                .expect("slice");
        assert_eq!(slice.target_name, "acc");
        // Block 1 (the while condition `i < n`) must be pulled in via control dependence + `i` def-use
        assert!(slice.blocks.contains(&1), "blocks={:?}", slice.blocks);
        assert!(slice.blocks.contains(&2), "blocks={:?}", slice.blocks);
        assert!(!slice.focus_spans.is_empty());
    }
}
