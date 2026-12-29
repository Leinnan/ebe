//! Dangling references that only show with what the called functions do.
//!
//! A file is checked on its own, from the signatures of what it calls, so that its result
//! stays good while other files change. It lists the functions where the body of a callee
//! could matter. Those few are checked again here, with summaries made from the MIR of the
//! callees. A summary is kept by the code of its functions and what their callees say, so an
//! edit remakes only those it changes. Nothing of this is written to disk, as the files are: it is made from what they
//! hold. What was found for a file is kept in memory while the file and the files whose
//! functions were read stay the same.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use ebe_cache::Hash;
use ebe_mir::borrows;
use ebe_mir::mir::Body;
use ebe_mir::stale;
use ebe_sema::scope::Env;
use ebe_sema::ty::{DefId, Diagnostic};
use serde::Serialize;

use crate::{Checked, Session};

/// The files whose bodies a summary was made from.
type Read = BTreeSet<String>;

/// A summary as this request knows it.
#[derive(Clone)]
pub(crate) struct Done<S> {
    /// `None` for a function nothing can be said about.
    value: Option<S>,
    read: Arc<Read>,
}

/// A function and where its body is, when it has one.
type Member = (DefId, Option<(Arc<Checked>, usize)>);

/// The summaries of functions that call each other, and what they were made from: the next
/// request compares the file results first, which costs nothing while a file stays, and the
/// code of a body only when its file was checked again.
struct Summarized<S> {
    members: Vec<Member>,
    /// What the functions they call besides each other said.
    outside: Vec<(DefId, Option<S>)>,
    values: Vec<Option<S>>,
}

impl<S: PartialEq> Summarized<S> {
    /// Whether this was made from what there is now, and whether from the very same results.
    fn matches(&self, members: &[Node], outside: &[(DefId, Option<S>)]) -> Option<bool> {
        if self.outside != outside || self.members.len() != members.len() {
            return None;
        }
        let mut same = true;
        for ((id, was), node) in self.members.iter().zip(members) {
            let now = node.file.as_ref().map(|(file, index, _)| (file, *index));
            match (was, now) {
                _ if *id != node.id => return None,
                (None, None) => {}
                (Some((was, old)), Some((now, new))) if Arc::ptr_eq(was, now) && *old == new => {}
                (Some((was, old)), Some((now, new)))
                    if was.body_hash(*old) == now.body_hash(new) =>
                {
                    same = false
                }
                _ => return None,
            }
        }
        Some(same)
    }
}

pub(crate) type Solved<S> = HashMap<DefId, Done<S>>;

/// One of the two analyses that summarize functions.
trait Analysis {
    type Summary: Clone + PartialEq + Serialize + Send + Sync + 'static;
    const NAME: &'static str;
    /// What a function says before anything is known of it, which is also what one without a
    /// body to read says.
    fn bottom() -> Option<Self::Summary>;
    fn callees(body: &Body, env: &Env) -> Vec<DefId>;
    fn declared(env: &Env, id: DefId) -> Option<Self::Summary>;
    fn summarize(
        body: &Body,
        env: &Env,
        closure_env: Option<DefId>,
        resolve: &mut dyn FnMut(DefId) -> Option<Self::Summary>,
    ) -> Self::Summary;
    fn solved<'a>(session: &'a mut Session<'_>) -> &'a mut Solved<Self::Summary>;
}

/// What a call certainly leaves dangling: [borrows].
struct Borrows;

impl Analysis for Borrows {
    type Summary = borrows::Summary;
    const NAME: &'static str = "borrows";
    fn bottom() -> Option<Self::Summary> {
        None
    }
    fn callees(body: &Body, env: &Env) -> Vec<DefId> {
        borrows::callees(body, env)
    }
    fn declared(env: &Env, id: DefId) -> Option<Self::Summary> {
        borrows::declared(env, id)
    }
    fn summarize(
        body: &Body,
        env: &Env,
        closure_env: Option<DefId>,
        resolve: &mut dyn FnMut(DefId) -> Option<Self::Summary>,
    ) -> Self::Summary {
        borrows::summarize(body, env, closure_env, resolve)
    }
    fn solved<'a>(session: &'a mut Session<'_>) -> &'a mut Solved<Self::Summary> {
        &mut session.summaries
    }
}

/// What a call may move or free: [stale].
struct Changes;

impl Analysis for Changes {
    type Summary = stale::Summary;
    const NAME: &'static str = "changes";
    fn bottom() -> Option<Self::Summary> {
        Some(Default::default())
    }
    fn callees(body: &Body, env: &Env) -> Vec<DefId> {
        stale::callees(body, env)
    }
    fn declared(_: &Env, _: DefId) -> Option<Self::Summary> {
        None
    }
    fn summarize(
        body: &Body,
        env: &Env,
        closure_env: Option<DefId>,
        resolve: &mut dyn FnMut(DefId) -> Option<Self::Summary>,
    ) -> Self::Summary {
        stale::summarize(body, env, closure_env, resolve)
    }
    fn solved<'a>(session: &'a mut Session<'_>) -> &'a mut Solved<Self::Summary> {
        &mut session.changes
    }
}

/// A function whose callees are being looked at.
struct Node {
    id: DefId,
    file: Option<(Arc<Checked>, usize, String)>,
    callees: Vec<DefId>,
    next: usize,
}

/// A function that calls itself, directly or not, is summarized again while what the others
/// say changes, but no more often than this.
const ROUNDS: u32 = 8;

/// Puts functions that call each other in the order to summarize them: those that are called
/// before those that call them, as far as that goes, and always the same for the same ones.
fn callees_first(members: &mut Vec<Node>) {
    if members.len() < 2 {
        return;
    }
    members.sort_by_key(|n| n.id);
    let place: HashMap<DefId, usize> =
        members.iter().enumerate().map(|(at, n)| (n.id, at)).collect();
    let mut seen = vec![false; members.len()];
    let mut order = Vec::with_capacity(members.len());
    for start in 0..members.len() {
        // a member, and whether all it calls has had its turn
        let mut work = vec![(start, false)];
        while let Some((at, called)) = work.pop() {
            if called {
                order.push(at);
            } else if !std::mem::replace(&mut seen[at], true) {
                work.push((at, true));
                let callees = members[at].callees.iter().filter_map(|id| place.get(id));
                work.extend(callees.map(|&callee| (callee, false)));
            }
        }
    }
    let mut taken: Vec<Option<Node>> = std::mem::take(members).into_iter().map(Some).collect();
    members.extend(order.into_iter().filter_map(|at| taken[at].take()));
}

fn hashed(value: &impl Serialize) -> Hash {
    crate::build::serialized_hash(value)
}

/// What was found across calls for one file, and what it was found from.
pub(crate) struct Kept {
    file: Arc<Checked>,
    read: Vec<(String, Arc<Checked>)>,
    found: Arc<Vec<Diagnostic>>,
}

impl Session<'_> {
    pub(crate) fn dangling_across_calls(
        &mut self,
        logical: &str,
        checked: &Arc<Checked>,
    ) -> Arc<Vec<Diagnostic>> {
        if checked.pending.is_empty() && checked.stale_pending.is_empty() {
            return Arc::default();
        }
        // what is asked of sources that are not the files says nothing about the files
        let keep = self.speculative.is_none();
        if keep
            && let Some(kept) = self.st.dangling.get(logical)
            && Arc::ptr_eq(&kept.file, checked)
        {
            let (read, found) = (kept.read.clone(), kept.found.clone());
            if read.iter().all(|(path, was)| {
                self.checked(path).is_some_and(|(now, _)| Arc::ptr_eq(&now, was))
            }) {
                return found;
            }
        }
        let env = self.packages().env.clone();
        let closure_env = env.core_fn("closure_env");
        let mut out = Vec::new();
        let mut read = Read::new();
        for &index in &checked.pending {
            let body = &checked.mir[index as usize];
            let (found, _) = borrows::check(body, &env, closure_env, &mut |id| {
                self.asked::<Borrows>(&env, closure_env, id, &mut read)
            });
            out.extend(found);
        }
        // a warning, so only of interest in the project's own files
        if logical.starts_with("src/") {
            for &index in &checked.stale_pending {
                out.extend(self.stale_in(
                    &env,
                    closure_env,
                    &checked.mir[index as usize],
                    &mut read,
                ));
            }
        }
        let found = Arc::new(out);
        if keep {
            let read = read
                .into_iter()
                .filter_map(|path| Some((path.clone(), self.checked(&path)?.0)))
                .collect();
            let kept = Kept { file: checked.clone(), read, found: found.clone() };
            self.st.dangling.insert(logical.to_string(), kept);
        }
        found
    }

    /// The references a body uses after a change to their container. Summaries are made only
    /// of the functions that could decide one: those that give back a reference, and then
    /// those whose change shows in what is found, until what is found does not depend on any
    /// function that was not read.
    fn stale_in(
        &mut self,
        env: &Env,
        closure_env: Option<DefId>,
        body: &Body,
        read: &mut Read,
    ) -> Vec<Diagnostic> {
        let mut known: BTreeSet<DefId> = stale::gives_references(body, env).into_iter().collect();
        loop {
            known.retain(|&id| Some(id) != closure_env);
            let said: Vec<(DefId, Option<stale::Summary>)> = known
                .iter()
                .map(|&id| (id, self.asked::<Changes>(env, closure_env, id, read)))
                .collect();
            let verdict = stale::check(body, env, closure_env, hashed(&said), &mut |id| {
                said.binary_search_by_key(&id, |(id, _)| *id).ok().and_then(|at| said[at].1.clone())
            });
            match verdict {
                stale::Verdict::Found(found) => return found,
                stale::Verdict::Needs(more) => {
                    let had = known.len();
                    known.extend(more.into_iter().filter(|&id| Some(id) != closure_env));
                    if known.len() == had {
                        return Vec::new();
                    }
                }
            }
        }
    }

    /// The summary of a function, noting in `read` the files it was made from.
    fn asked<A: Analysis>(
        &mut self,
        env: &Env,
        closure_env: Option<DefId>,
        id: DefId,
        read: &mut Read,
    ) -> Option<A::Summary> {
        if let Some(declared) = A::declared(env, id) {
            return Some(declared);
        }
        if !A::solved(self).contains_key(&id) {
            self.solve::<A>(env, closure_env, id);
        }
        let done = &A::solved(self)[&id];
        read.extend(done.read.iter().cloned());
        done.value.clone()
    }

    fn node<A: Analysis>(&mut self, env: &Env, closure_env: Option<DefId>, id: DefId) -> Node {
        let file = self.logical_of(id.file).and_then(|logical| {
            let (file, _) = self.checked(&logical)?;
            let index = file.mir.iter().position(|b| b.def == id)?;
            Some((file, index, logical))
        });
        let mut callees = file
            .as_ref()
            .map_or_else(Vec::new, |(file, index, _)| A::callees(&file.mir[*index], env));
        callees.retain(|&callee| Some(callee) != closure_env);
        Node { id, file, callees, next: 0 }
    }

    /// Summarizes `root` and all it calls. Functions that call each other are solved together
    /// (the strongly connected components of the call graph, in Tarjan's order), so that what
    /// is found does not depend on which of them was asked for first.
    fn solve<A: Analysis>(&mut self, env: &Env, closure_env: Option<DefId>, root: DefId) {
        // for each function met, when it was met and the earliest it leads back to
        let mut met: HashMap<DefId, (usize, usize)> = HashMap::new();
        let mut open: Vec<Node> = Vec::new();
        let mut path = vec![self.node::<A>(env, closure_env, root)];
        met.insert(root, (0, 0));
        while let Some(node) = path.last_mut() {
            let id = node.id;
            if let Some(&callee) = node.callees.get(node.next) {
                node.next += 1;
                if A::solved(self).contains_key(&callee) {
                    continue;
                }
                match met.get(&callee) {
                    Some(&(when, _)) => {
                        let low = &mut met.get_mut(&id).expect("on the path").1;
                        *low = (*low).min(when);
                    }
                    None => {
                        let when = met.len();
                        met.insert(callee, (when, when));
                        path.push(self.node::<A>(env, closure_env, callee));
                    }
                }
                continue;
            }
            let (when, low) = met[&id];
            open.push(path.pop().expect("a node is on the path"));
            if let Some(caller) = path.last() {
                let of = &mut met.get_mut(&caller.id).expect("on the path").1;
                *of = (*of).min(low);
            }
            if when == low {
                // those met after it that are still open are its component
                let (component, rest) =
                    std::mem::take(&mut open).into_iter().partition(|n| met[&n.id].0 >= when);
                open = rest;
                self.solve_together::<A>(env, closure_env, component);
            }
        }
    }

    /// The summaries of functions that call each other, when all they call besides is done.
    fn solve_together<A: Analysis>(
        &mut self,
        env: &Env,
        closure_env: Option<DefId>,
        mut members: Vec<Node>,
    ) {
        callees_first(&mut members);
        let ids: Vec<DefId> = members.iter().map(|n| n.id).collect();
        let place: HashMap<DefId, usize> =
            ids.iter().enumerate().map(|(at, id)| (*id, at)).collect();
        let outside: BTreeSet<DefId> = members
            .iter()
            .flat_map(|n| n.callees.iter().copied())
            .filter(|id| !place.contains_key(id))
            .collect();
        let mut read = Read::new();
        for n in &members {
            if let Some((_, _, logical)) = &n.file {
                read.insert(logical.clone());
            }
        }
        let given: Vec<(DefId, Option<A::Summary>)> = outside
            .iter()
            .map(|id| {
                let done = &A::solved(self)[id];
                read.extend(done.read.iter().cloned());
                (*id, done.value.clone())
            })
            .collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        let key = hashed(&(A::NAME, &sorted));
        let kept = env.memo::<Summarized<A::Summary>>(key);
        let same = kept.as_ref().and_then(|kept| kept.matches(&members, &given));
        let values = match (&kept, same) {
            (Some(kept), Some(_)) => kept.values.clone(),
            _ => {
                let mut values: Vec<Option<A::Summary>> =
                    members.iter().map(|_| A::bottom()).collect();
                let solved = A::solved(self);
                let mut rounds = vec![0u32; members.len()];
                let mut work: BTreeSet<usize> = (0..members.len()).collect();
                while let Some(at) = work.pop_first() {
                    let Some((file, index, _)) = &members[at].file else { continue };
                    if rounds[at] == ROUNDS {
                        continue;
                    }
                    rounds[at] += 1;
                    let value = A::summarize(&file.mir[*index], env, closure_env, &mut |id| {
                        A::declared(env, id).or_else(|| match place.get(&id) {
                            Some(&member) => values[member].clone(),
                            None => solved.get(&id).and_then(|done| done.value.clone()),
                        })
                    });
                    if values[at].as_ref() != Some(&value) {
                        values[at] = Some(value);
                        work.extend(
                            (0..members.len()).filter(|&m| members[m].callees.contains(&ids[at])),
                        );
                    }
                }
                values
            }
        };
        // made anew, or found to hold for newer results, which a later request then knows
        // by their identity
        if same != Some(true) {
            let bodies = members
                .iter()
                .map(|n| (n.id, n.file.as_ref().map(|(file, at, _)| (file.clone(), *at))));
            let kept =
                Summarized { members: bodies.collect(), outside: given, values: values.clone() };
            env.memoize(key, Arc::new(kept));
        }
        let read = Arc::new(read);
        for (id, value) in ids.into_iter().zip(values) {
            let done = Done { value, read: read.clone() };
            A::solved(self).insert(id, done);
        }
    }
}
