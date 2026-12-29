//! Exhaustiveness and reachability checking for `match`, after Maranget's usefulness
//! algorithm.

use crate::hir::{Body, PatId, PatKind};
use crate::scope::{AdtKind, Env};
use crate::ty::{Lit, Ty};

#[derive(Debug, Clone, PartialEq)]
enum Ctor {
    Variant(u32),
    Struct,
    Bool(bool),
    Lit(Lit),
    /// A range pattern. Ranges are compared as written, not by the values they cover, so
    /// they never complete a type on their own: a `_` arm is still needed.
    Range(Lit, Lit, bool),
}

#[derive(Debug, Clone)]
enum P {
    Wild,
    Ctor(Ctor, Vec<P>),
}

fn strip_refs(ty: &Ty) -> &Ty {
    match ty {
        Ty::Ref(inner, _) => strip_refs(inner),
        other => other,
    }
}

fn field_types(env: &Env, ty: &Ty, ctor: &Ctor) -> Vec<Ty> {
    let Ty::Adt(id, targs) = strip_refs(ty) else { return Vec::new() };
    let Some(adt) = env.adt(*id) else { return Vec::new() };
    let fields = match ctor {
        Ctor::Variant(i) => adt.fields(Some(*i)),
        Ctor::Struct => adt.fields(None),
        _ => return Vec::new(),
    };
    fields.iter().map(|f| f.ty.subst(targs)).collect()
}

/// The rows a pattern stands for: one per combination of its `|` alternatives.
fn convert(body: &Body, env: &Env, pat: PatId) -> Vec<P> {
    let pat = body.pat(pat);
    match &pat.kind {
        PatKind::Wild | PatKind::Bind { .. } | PatKind::Error => vec![P::Wild],
        PatKind::Lit(Lit::Bool(b)) => vec![P::Ctor(Ctor::Bool(*b), Vec::new())],
        PatKind::Lit(l) => vec![P::Ctor(Ctor::Lit(l.clone()), Vec::new())],
        PatKind::Range { low, high, inclusive } => {
            vec![P::Ctor(Ctor::Range(low.clone(), high.clone(), *inclusive), Vec::new())]
        }
        PatKind::Deref(inner) => convert(body, env, *inner),
        PatKind::Or(alternatives) => {
            alternatives.iter().flat_map(|alt| convert(body, env, *alt)).collect()
        }
        PatKind::Adt { adt, variant, fields } => {
            let arity = env.adt(*adt).map_or(0, |a| a.fields(*variant).len());
            let ctor = match variant {
                Some(v) => Ctor::Variant(*v),
                None => Ctor::Struct,
            };
            let mut rows = vec![vec![P::Wild; arity]];
            for (index, sub) in fields {
                if *index as usize >= arity {
                    continue;
                }
                let choices = convert(body, env, *sub);
                rows = rows
                    .iter()
                    .flat_map(|row| {
                        choices.iter().map(move |choice| {
                            let mut row = row.clone();
                            row[*index as usize] = choice.clone();
                            row
                        })
                    })
                    .collect();
            }
            rows.into_iter().map(|subs| P::Ctor(ctor.clone(), subs)).collect()
        }
    }
}

/// All constructors of a type, if the set is finite.
fn signature(env: &Env, ty: &Ty) -> Option<Vec<Ctor>> {
    match strip_refs(ty) {
        Ty::Bool => Some(vec![Ctor::Bool(true), Ctor::Bool(false)]),
        Ty::Adt(id, _) => match &env.adt(*id)?.kind {
            AdtKind::Struct(_) => Some(vec![Ctor::Struct]),
            AdtKind::Enum(vs) => Some((0..vs.len() as u32).map(Ctor::Variant).collect()),
        },
        _ => None,
    }
}

fn specialize(matrix: &[Vec<P>], ctor: &Ctor, arity: usize) -> Vec<Vec<P>> {
    matrix
        .iter()
        .filter_map(|row| match &row[0] {
            P::Wild => {
                let mut new = vec![P::Wild; arity];
                new.extend_from_slice(&row[1..]);
                Some(new)
            }
            P::Ctor(c, args) if c == ctor => {
                let mut new = args.clone();
                new.resize(arity, P::Wild);
                new.extend_from_slice(&row[1..]);
                Some(new)
            }
            P::Ctor(..) => None,
        })
        .collect()
}

fn useful(env: &Env, matrix: &[Vec<P>], row: &[P], tys: &[Ty]) -> bool {
    let Some(first) = row.first() else { return matrix.is_empty() };
    let ty = tys.first().cloned().unwrap_or(Ty::Error);
    match first {
        P::Ctor(ctor, args) => {
            let mut ftys = field_types(env, &ty, ctor);
            ftys.resize(args.len(), Ty::Error);
            let spec = specialize(matrix, ctor, args.len());
            let mut new_row = args.clone();
            new_row.extend_from_slice(&row[1..]);
            ftys.extend_from_slice(tys.get(1..).unwrap_or(&[]));
            useful(env, &spec, &new_row, &ftys)
        }
        P::Wild => {
            let used: Vec<&Ctor> = matrix
                .iter()
                .filter_map(|r| match &r[0] {
                    P::Ctor(c, _) => Some(c),
                    P::Wild => None,
                })
                .collect();
            let sig = signature(env, &ty);
            let complete =
                sig.as_ref().is_some_and(|s| !s.is_empty() && s.iter().all(|c| used.contains(&c)));
            if complete {
                sig.unwrap().iter().any(|ctor| {
                    let mut ftys = field_types(env, &ty, ctor);
                    let arity = ftys.len();
                    let spec = specialize(matrix, ctor, arity);
                    let mut new_row = vec![P::Wild; arity];
                    new_row.extend_from_slice(&row[1..]);
                    ftys.extend_from_slice(tys.get(1..).unwrap_or(&[]));
                    useful(env, &spec, &new_row, &ftys)
                })
            } else {
                let default: Vec<Vec<P>> = matrix
                    .iter()
                    .filter(|r| matches!(r[0], P::Wild))
                    .map(|r| r[1..].to_vec())
                    .collect();
                useful(env, &default, &row[1..], tys.get(1..).unwrap_or(&[]))
            }
        }
    }
}

pub struct MatchReport {
    /// Description of a value no arm covers.
    pub missing: Option<String>,
    /// Every arm that would cover what is missing, as a pattern: `Shape::Circle(_)`,
    /// `false`, or `_` when the type has no constructors to name.
    pub missing_arms: Vec<String>,
    /// Indices of arms that can never match.
    pub unreachable: Vec<usize>,
}

/// `guarded[i]` says that arm `i` has a guard: it may decline a value its pattern matches, so
/// it covers nothing for the arms after it.
pub fn check_match(
    body: &Body,
    env: &Env,
    scrut_ty: &Ty,
    arms: &[PatId],
    guarded: &[bool],
) -> MatchReport {
    let tys = [scrut_ty.clone()];
    let mut matrix: Vec<Vec<P>> = Vec::new();
    let mut unreachable = Vec::new();
    for (i, arm) in arms.iter().enumerate() {
        // a pattern that did not check says nothing about what the arm covers
        if matches!(body.pat(*arm).kind, PatKind::Error) {
            continue;
        }
        let rows: Vec<Vec<P>> = convert(body, env, *arm).into_iter().map(|p| vec![p]).collect();
        if !rows.iter().any(|row| useful(env, &matrix, row, &tys)) {
            unreachable.push(i);
        }
        if !guarded.get(i).copied().unwrap_or(false) {
            matrix.extend(rows);
        }
    }
    let mut missing = None;
    let mut missing_arms = Vec::new();
    // the arms of a match on a whole number or a `char` are compared by the values they
    // cover: ranges and literals that leave no value out are exhaustive
    let uncovered = match first_uncovered(&matrix, scrut_ty) {
        Some(Covered::All) => return MatchReport { missing, missing_arms, unreachable },
        Some(Covered::AllBut(value)) => Some(value),
        None => None,
    };
    if useful(env, &matrix, &[P::Wild], &tys) {
        // Name a concrete uncovered constructor when the type is an enum or bool.
        let mut witness = "not all possible values are covered; add a `_` arm".to_string();
        if let Some(sig) = signature(env, scrut_ty) {
            for ctor in sig {
                let arity = field_types(env, scrut_ty, &ctor).len();
                let row = [P::Ctor(ctor.clone(), vec![P::Wild; arity])];
                if useful(env, &matrix, &row, &tys) {
                    witness = match (&ctor, strip_refs(scrut_ty)) {
                        (Ctor::Variant(i), Ty::Adt(id, _)) => {
                            let name = env
                                .adt(*id)
                                .and_then(|a| a.variants().get(*i as usize).map(|v| v.name.clone()))
                                .unwrap_or_default();
                            let suffix = if arity > 0 { "(..)" } else { "" };
                            format!("`{name}{suffix}` is not covered")
                        }
                        (Ctor::Bool(b), _) => format!("`{b}` is not covered"),
                        _ => witness,
                    };
                    break;
                }
            }
        }
        if let Some(value) = uncovered {
            witness = format!("`{value}` is not covered; add an arm for it or a `_` arm");
        }
        missing = Some(witness);
        missing_arms = arms_for(env, scrut_ty, &matrix, &tys);
    }
    MatchReport { missing, missing_arms, unreachable }
}

/// The patterns of the constructors of `scrut_ty` that no row of `matrix` covers.
fn arms_for(env: &Env, scrut_ty: &Ty, matrix: &[Vec<P>], tys: &[Ty]) -> Vec<String> {
    let Some(sig) = signature(env, scrut_ty) else { return vec!["_".to_string()] };
    let mut out = Vec::new();
    for ctor in sig {
        let arity = field_types(env, scrut_ty, &ctor).len();
        let row = [P::Ctor(ctor.clone(), vec![P::Wild; arity])];
        if !useful(env, matrix, &row, tys) {
            continue;
        }
        let pattern = match (&ctor, strip_refs(scrut_ty)) {
            (Ctor::Variant(i), Ty::Adt(id, _)) => {
                let Some(adt) = env.adt(*id) else { continue };
                let Some(variant) = adt.variants().get(*i as usize) else { continue };
                // the variants of `Option` and `Result` need no type before them
                let prelude = matches!(variant.name.as_str(), "Some" | "None" | "Ok" | "Err");
                let path = if prelude {
                    variant.name.clone()
                } else {
                    format!("{}::{}", adt.name, variant.name)
                };
                match variant.kind {
                    crate::item_tree::VariantKind::Unit => path,
                    crate::item_tree::VariantKind::Tuple => {
                        format!("{path}({})", vec!["_"; arity].join(", "))
                    }
                    crate::item_tree::VariantKind::Record => format!("{path} {{ .. }}"),
                }
            }
            (Ctor::Bool(b), _) => b.to_string(),
            _ => "_".to_string(),
        };
        out.push(pattern);
    }
    if out.is_empty() {
        out.push("_".to_string());
    }
    out
}

enum Covered {
    All,
    /// The smallest value no arm covers, as a pattern names it.
    AllBut(String),
}

/// What the rows of a match on an integer or a `char` cover between them, when each is a
/// literal or a range: `None` for any other match.
fn first_uncovered(matrix: &[Vec<P>], scrut_ty: &Ty) -> Option<Covered> {
    let (min, max) = match strip_refs(scrut_ty) {
        Ty::Int(int) => int.range(),
        Ty::Char => (0, char::MAX as i128),
        _ => return None,
    };
    let number = |lit: &Lit| match lit {
        Lit::Int(v) => Some(*v),
        Lit::Char(c) => Some(*c as i128),
        _ => None,
    };
    let mut spans: Vec<(i128, i128)> = Vec::new();
    for row in matrix {
        match row.first()? {
            // a `_` arm: the usual check has the answer
            P::Wild => return None,
            P::Ctor(Ctor::Lit(lit), _) => {
                let v = number(lit)?;
                spans.push((v, v));
            }
            P::Ctor(Ctor::Range(low, high, inclusive), _) => {
                let (low, high) = (number(low)?, number(high)?);
                spans.push((low, if *inclusive { high } else { high - 1 }));
            }
            P::Ctor(..) => return None,
        }
    }
    if spans.is_empty() {
        return None;
    }
    spans.sort_unstable();
    let mut next = min;
    for (low, high) in spans {
        if low > next {
            break;
        }
        next = next.max(high + 1);
    }
    // the surrogates are not `char`s: a range up to `'\u{D7FF}'` goes on at `'\u{E000}'`
    if matches!(strip_refs(scrut_ty), Ty::Char) && (0xD800..0xE000).contains(&next) {
        return None;
    }
    if next > max {
        return Some(Covered::All);
    }
    Some(Covered::AllBut(match strip_refs(scrut_ty) {
        Ty::Char => match char::from_u32(next as u32) {
            Some(c) if !c.is_control() => format!("'{c}'"),
            _ => format!("'\\u{{{next:X}}}'"),
        },
        _ => next.to_string(),
    }))
}
