//! Constants that only running code can work out, where their values are needed to resolve
//! the declarations: an array length, say, that is what a `const fn` returns.
//!
//! A package is built without them first. The compile-time interpreter then runs what they
//! call, and the package is built again with the values, until they no longer change. The
//! values are inputs of that build, so nothing cached for other values is taken for it.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use ebe_mir::mir::{Body, ConstValue};
use ebe_sema::scope::{Env, KnownConst, PackageScope};
use ebe_sema::ty::{DefId, FileId, Lit, Ty};

use crate::include::Included;
use crate::*;

/// Values that rest on one another more deeply than this are not worked out.
const MAX_ROUNDS: usize = 8;

/// What the packages were resolved from besides declarations: bodies that were run to work
/// out constants, or checked to find the types behind `impl Trait`. The packages are what
/// they are only while these stay.
#[derive(Default, Clone)]
pub(crate) struct BodyInputs {
    pub files: BTreeMap<String, Hash>,
    pub includes: Vec<Included>,
    /// The files with functions that return `impl Trait`: unlike the others, an edit that
    /// finds the same types in one of them changes nothing.
    pub hidden: BTreeMap<String, (Hash, crate::hidden::Found)>,
}

/// The constants of a package whose values its declarations or other code may need now.
fn requests(scope: &PackageScope) -> BTreeSet<DefId> {
    let computed = scope.consts.values().filter(|c| {
        c.eval_in_mir
            && c.generics.is_empty()
            && matches!(c.ty, Ty::Int(_) | Ty::Bool | Ty::Char | Ty::Str)
    });
    scope.wanted.iter().copied().chain(computed.map(|c| c.id)).collect()
}

impl Session<'_> {
    /// Build the packages of one level again with the values of the constants that running
    /// code works out. `env` holds them as they were built without.
    /// Returns whether any package was built again.
    pub(crate) fn work_out_constants(
        &mut self,
        jobs: &[PackageJob],
        env: &mut Env,
        inputs: &mut BodyInputs,
        hidden: &crate::hidden::Types,
    ) -> bool {
        let mut requested: Vec<BTreeSet<DefId>> = jobs
            .iter()
            .map(|job| env.package_scope(&job.pkg).map(requests).unwrap_or_default())
            .collect();
        if requested.iter().all(BTreeSet::is_empty) {
            return false;
        }
        let mut rebuilt = false;
        let mut known: Vec<BTreeMap<DefId, KnownConst>> = vec![BTreeMap::new(); jobs.len()];
        // checked against the packages as they are in this round
        let mut checked: HashMap<FileId, Option<Arc<Checked>>> = HashMap::new();
        for _ in 0..MAX_ROUNDS {
            let mut changed = Vec::new();
            for (at, job) in jobs.iter().enumerate() {
                let mut values = BTreeMap::new();
                for &id in &requested[at] {
                    let Some(sig) = env.package_scope(&job.pkg).and_then(|s| s.consts.get(&id))
                    else {
                        continue;
                    };
                    let value = if !sig.generics.is_empty() {
                        continue;
                    } else if sig.eval_in_mir {
                        let ty = sig.ty.clone();
                        self.evaluate(id, &ty, env, &mut checked, inputs)
                    } else if let Some(value) = &sig.value {
                        KnownConst::Value(value.clone())
                    } else if let Some(failed) = known[at].get(&id) {
                        failed.clone()
                    } else {
                        continue;
                    };
                    values.insert(id, value);
                }
                if values != known[at] {
                    known[at] = values;
                    changed.push(at);
                }
            }
            if changed.is_empty() {
                return rebuilt;
            }
            rebuilt = true;
            for at in changed {
                let job = &jobs[at];
                let record = self.build_with_known(job, &known[at], env);
                env.insert(record.value.clone());
                requested[at].extend(requests(&record.value));
                crate::hidden::apply(env, &job.pkg, hidden);
            }
            checked.clear();
        }
        rebuilt
    }

    fn build_with_known(
        &mut self,
        job: &PackageJob,
        known: &BTreeMap<DefId, KnownConst>,
        env: &Env,
    ) -> Arc<PackageRecord> {
        // apart from the package as built without them, which is kept too
        let key = format!("{}\0known", job.pkg);
        let mut fp = Fingerprint::new("package with constants");
        fp.hash(&job.fp).bytes(&postcard::to_stdvec(known).unwrap_or_default());
        let fp = fp.finish();
        if let Some(record) =
            self.remembered_where(Stage::Packages, &key, fp, |record: &PackageRecord| {
                record.dependencies.matches(env)
            })
        {
            return record;
        }
        let stored = self.engine.cache.get_if(Stage::Packages, &key, fp, |payload: &[u8]| {
            let (dependencies, body) = postcard::take_from_bytes::<Dependencies>(payload).ok()?;
            if !dependencies.matches(env) {
                return None;
            }
            let scope: PackageScope = postcard::from_bytes(body).ok()?;
            Some(Tracked { dependencies, value: Arc::new(scope) })
        });
        let record = match stored {
            Some(record) => {
                self.st.counters.disk_hits += 1;
                Arc::new(record)
            }
            None => {
                let input = job.input(known.clone());
                let ((scope, dependencies), tainted) =
                    ice::tainted(|| Dependencies::record(env, || build_package(&input, env)));
                self.count(Stage::Packages);
                if self.persist && !tainted {
                    let payload = postcard::to_stdvec(&(&dependencies, &scope)).unwrap_or_default();
                    self.st.pending.push(Entry {
                        stage: Stage::Packages,
                        key: key.clone(),
                        fingerprint: fp,
                        payload,
                    });
                }
                Arc::new(Tracked { dependencies, value: Arc::new(scope) })
            }
        };
        self.remember(Stage::Packages, &key, fp, record.clone());
        record
    }

    /// Run the initializer of a constant, checking the files whose functions it reaches.
    fn evaluate(
        &mut self,
        id: DefId,
        ty: &Ty,
        env: &Env,
        checked: &mut HashMap<FileId, Option<Arc<Checked>>>,
        inputs: &mut BodyInputs,
    ) -> KnownConst {
        loop {
            let missing: RefCell<BTreeSet<FileId>> = RefCell::default();
            let result = {
                let body_of = |def: DefId| -> Option<&Body> {
                    match checked.get(&def.file) {
                        Some(file) => file.as_ref()?.mir.iter().find(|body| body.def == def),
                        None => {
                            missing.borrow_mut().insert(def.file);
                            None
                        }
                    }
                };
                ebe_mir::mono::eval_constant(id, env, &body_of)
            };
            let missing = missing.into_inner();
            if missing.is_empty() {
                let value = match result {
                    Ok(ConstValue::Int(v)) if *ty == Ty::Char => {
                        u32::try_from(v).ok().and_then(char::from_u32).map(Lit::Char)
                    }
                    Ok(ConstValue::Int(v)) => Some(Lit::Int(v)),
                    Ok(ConstValue::Bool(b)) => Some(Lit::Bool(b)),
                    Ok(ConstValue::Str(s)) => Some(Lit::Str(s)),
                    Ok(_) => None,
                    // what follows from an error that is reported where it is says nothing
                    Err(failure) if ebe_mir::const_eval::follows_from_errors(&failure.message) => {
                        None
                    }
                    Err(failure) => return KnownConst::Unusable(Some(failure)),
                };
                return value.map_or(KnownConst::Unusable(None), KnownConst::Value);
            }
            for file in missing {
                let found = self.checked_against(file, env);
                if let Some((logical, file_checked)) = &found {
                    if let Some(hash) = self.content_hash(logical) {
                        inputs.files.insert(logical.clone(), hash);
                    }
                    inputs.includes.extend(file_checked.includes.iter().cloned());
                }
                checked.insert(file, found.map(|(_, checked)| checked));
            }
        }
    }

    /// A file checked against `env`, which may be short of packages that come after it.
    /// Nothing of it is written to the caches: the check of the whole program does that.
    fn checked_against(&mut self, file: FileId, env: &Env) -> Option<(String, Arc<Checked>)> {
        let logical = self.logical_of(file)?;
        let (id, _, base) = self.checked_inputs(&logical)?;
        if let Some(record) = self.remembered_checked(&logical, base, env) {
            return Some((logical, record.value.clone()));
        }
        let syntax = self.parse(&logical)?;
        let abs = self.absolute(&logical);
        let file = CheckFile { key: &logical, id, abs: &abs, includes: &self.engine.includes };
        let (made, _, _) =
            make_checked(None, &self.engine.cache, false, (file, base), &syntax, env);
        let checked = made?.value.value.clone();
        Some((logical, checked))
    }
}
