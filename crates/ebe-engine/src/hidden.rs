//! The types behind `impl Trait`. They come from the bodies of the functions that hide them,
//! yet callers depend on them as on the rest of a signature: auto traits, sizes and the code
//! made for a call follow from them.
//!
//! A package is built without them. The bodies of the functions that have one are then
//! checked, which needs no hidden type of another (a call of one of those is of its `impl`
//! type), the types found are put into one another, and the results are made part of the
//! package's signatures. What depends on a signature so sees a change of the type behind it,
//! and only that: an edit of a body that keeps the type reaches no caller.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ebe_sema::scope::{Env, Hidden};
use ebe_sema::ty::{DefId, FileId, Ty};

use crate::const_values::BodyInputs;
use crate::*;

/// What the bodies of one file were found to put behind their `impl`s.
pub(crate) type Found = Vec<(DefId, Vec<Option<Ty>>)>;

/// The hidden types of the packages of one level.
pub(crate) type Types = HashMap<DefId, Vec<Hidden>>;

/// Functions whose hidden types are made of one another's further than this are taken to go
/// round: each step that does not is a function of its own.
const MAX_NESTING: usize = 128;

/// Put the hidden types into the signatures of a package.
pub(crate) fn apply(env: &mut Env, pkg: &str, types: &Types) {
    let Some(scope) = env.package_scope(pkg) else { return };
    if !types.keys().any(|id| scope.fns.contains_key(id)) {
        return;
    }
    let mut scope = scope.clone();
    let own: Vec<(DefId, Vec<Hidden>)> = types
        .iter()
        .filter(|(id, _)| scope.fns.contains_key(id))
        .map(|(id, hidden)| (*id, hidden.clone()))
        .collect();
    scope.set_hidden(own.iter().map(|(id, hidden)| (id, hidden)));
    env.insert(Arc::new(scope));
}

enum Failure {
    /// Reported in the body that does not settle the type.
    Unknown,
    /// The functions whose types are made of one another's, the first one again at the end.
    Cycle(Vec<DefId>),
}

/// `ty` with every `impl Trait` in it replaced by what is behind it, however deeply.
fn expand(
    env: &Env,
    raw: &HashMap<DefId, Vec<Option<Ty>>>,
    ty: &Ty,
    within: &mut Vec<DefId>,
) -> Result<Ty, Failure> {
    if !ty.has_opaque() {
        return Ok(ty.clone());
    }
    let mut failure = None;
    let parts = ty.map_parts(&mut |t| {
        expand(env, raw, t, within).unwrap_or_else(|f| {
            failure.get_or_insert(f);
            Ty::Error
        })
    });
    if let Some(failure) = failure {
        return Err(failure);
    }
    let Ty::Opaque(opaque) = &parts else { return Ok(parts) };
    let Some(found) = raw.get(&opaque.def) else {
        // of a package below, whose types are already whole
        let revealed = env.reveal(&parts).into_owned();
        return if revealed.has_opaque() { Err(Failure::Unknown) } else { Ok(revealed) };
    };
    if within.contains(&opaque.def) || within.len() >= MAX_NESTING {
        let from = within.iter().position(|d| *d == opaque.def).unwrap_or(0);
        let mut round = within[from..].to_vec();
        round.push(opaque.def);
        return Err(Failure::Cycle(round));
    }
    let Some(Some(hidden)) = found.get(opaque.index as usize) else { return Err(Failure::Unknown) };
    within.push(opaque.def);
    let out = expand(env, raw, &hidden.subst(&opaque.args), within);
    within.pop();
    out
}

fn cycle_message(env: &Env, id: DefId, round: &[DefId]) -> String {
    let name = |id: &DefId| env.fn_sig(*id).map_or("?", |s| s.name.as_str());
    let through: Vec<String> =
        round[1..].iter().map(|d| format!("what `{}` returns", name(d))).collect();
    format!(
        "the type that `{}` returns behind `impl` would contain itself: it is made of {}. Return a \
         `Box<dyn Trait>` somewhere on the way",
        name(&id),
        through.join(", which is made of ")
    )
}

impl Session<'_> {
    /// What the functions of a file that return `impl Trait` put behind it.
    fn hidden_in(&mut self, logical: &str, env: &Env) -> Option<Found> {
        let id = self.file_id(logical)?;
        let syntax = self.parse(logical)?;
        let abs = self.absolute(logical);
        let includes = &self.engine.includes;
        let tree = syntax.parse.tree();
        ice::catch(|| {
            let reader = |written: &str| includes.read(&abs, written).1;
            ebe_sema::hidden_types(id, &tree, env, &reader)
        })
        .ok()
    }

    /// Find the types behind the `impl Trait`s of the packages of one level, and put them into
    /// their signatures in `env`.
    pub(crate) fn work_out_hidden(
        &mut self,
        jobs: &[PackageJob],
        env: &mut Env,
        inputs: &mut BodyInputs,
    ) -> Types {
        let mut hiding: Vec<DefId> = Vec::new();
        let mut files: BTreeSet<FileId> = BTreeSet::new();
        for job in jobs {
            let Some(scope) = env.package_scope(&job.pkg) else { continue };
            for sig in scope.fns.values().filter(|s| !s.opaques.is_empty()) {
                hiding.push(sig.id);
                files.insert(sig.id.file);
            }
        }
        if hiding.is_empty() {
            return Types::new();
        }
        let mut raw: HashMap<DefId, Vec<Option<Ty>>> = HashMap::new();
        for file in files {
            let Some(logical) = self.logical_of(file) else { continue };
            let Some(found) = self.hidden_in(&logical, env) else { continue };
            if let Some(hash) = self.content_hash(&logical) {
                inputs.hidden.insert(logical, (hash, found.clone()));
            }
            raw.extend(found);
        }
        let mut types = Types::new();
        for &id in &hiding {
            let Some(sig) = env.fn_sig(id) else { continue };
            let args: Vec<Ty> = (0..sig.generics.len() as u32).map(Ty::Param).collect();
            let hidden = (0..sig.opaques.len() as u32)
                .map(|index| {
                    let opaque = Ty::Opaque(Box::new(ebe_sema::ty::OpaqueTy {
                        def: id,
                        index,
                        args: args.clone(),
                    }));
                    match expand(env, &raw, &opaque, &mut Vec::new()) {
                        Ok(ty) => Hidden::Known(ebe_sema::traits::normalize(env, &[], None, &ty)),
                        Err(Failure::Cycle(round)) if round.first() == Some(&id) => {
                            Hidden::Cycle(cycle_message(env, id, &round))
                        }
                        Err(_) => Hidden::Unknown,
                    }
                })
                .collect();
            types.insert(id, hidden);
        }
        for job in jobs {
            apply(env, &job.pkg, &types);
        }
        types
    }

    /// Whether the bodies that hidden types were taken from, where they have been edited,
    /// still have the same ones. The packages kept for them then stay as they are.
    pub(crate) fn hidden_types_unchanged(&mut self) -> bool {
        let kept: BTreeMap<String, (Hash, Found)> = self.st.disk_packages_bodies.hidden.clone();
        for (logical, (hash, found)) in kept {
            let Some(current) = self.content_hash(&logical) else { return false };
            if current == hash {
                continue;
            }
            let Some(packages) = self.st.disk_packages.clone() else { return false };
            // declarations that changed are a reason of their own to resolve again
            let items = self.items(&logical).map(|it| it.hash);
            if items.as_ref() != self.st.disk_packages_items.get(&logical) {
                return false;
            }
            if self.hidden_in(&logical, &packages.env).as_ref() != Some(&found) {
                return false;
            }
            if let Some(entry) = self.st.disk_packages_bodies.hidden.get_mut(&logical) {
                entry.0 = current;
            }
        }
        true
    }
}
