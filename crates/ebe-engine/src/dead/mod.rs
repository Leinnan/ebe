//! Items, fields and variants that nothing uses.
//!
//! This is about the project as a whole, and a file is checked on its own, so it is worked
//! out apart from checking. What each file declares and names is read from its syntax
//! ([facts]) and kept in memory while the file is the same: an edit reads one file again and
//! checks nothing that it did not check before. Following the names from what always runs is
//! then a walk over those lists. Only a field that no code reads by name needs more: the
//! types are looked at ([observe]), in case something reads the value as a whole.
//!
//! What is asked is always whether a use can be ruled out. Code that does not parse could
//! hold any use, so nothing is said while there is such code.

mod facts;
mod observe;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ebe_cache::Hash;
use ebe_sema::item_tree::DefKind;
use ebe_sema::ty::{Code, DefId, DiagData, Diagnostic, Severity, Span};
use ebe_syntax::{AstNode, Parse, SyntaxKind, ast};

pub(crate) use facts::Facts;
pub(crate) use observe::NotedFiles;

/// The last `Project`, with the numbers of the facts it was made of.
pub(crate) type KnownProject = Option<(Vec<(String, u64)>, Arc<Project>)>;
use facts::{Item, Keys, Kind, Mentions, Names};

use crate::{Checked, Session, workspace};

/// The warnings of the project, by file.
pub(crate) type Findings = HashMap<String, Vec<Diagnostic>>;

/// The facts read from each file, while it is what it was read from.
pub(crate) type Known = HashMap<String, (Hash, Arc<Facts>)>;

/// The warnings that `[lints]` can set and that this module reports.
const CODES: [Code; 3] = [Code::DeadCode, Code::UnusedField, Code::UnusedVariant];

/// Finishes what was found about one body's assignments with what only the syntax tells.
/// `None` when the function around it has code under a `#[cfg]`, which may read what this
/// target does not.
pub(crate) fn assignment(parse: &Parse, mut found: Diagnostic) -> Option<Diagnostic> {
    let token = parse.syntax().token_at_offset(found.span.0.into()).right_biased()?;
    let function = token.parent_ancestors().find(|n| n.kind() == SyntaxKind::FN);
    if function.is_some_and(|f| {
        f.descendants().filter_map(ast::Attr::cast).any(|a| a.name().as_deref() == Some("cfg"))
    }) {
        return None;
    }
    // the value a `let` starts with is not an assignment to remove
    let initial = token.parent_ancestors().any(|node| {
        node.kind() == SyntaxKind::LET_STMT
            && node.last_child().is_some_and(|value| {
                let range = value.text_range();
                (u32::from(range.start()), u32::from(range.end())) == found.span
            })
    });
    if initial && let Some(name) = found.data.as_ref().and_then(|d| d.name.as_deref()) {
        found.message = format!(
            "the first value of `{name}` is never read; declare `{name}` without it, as `let {name}: T;`"
        );
    }
    Some(found)
}

/// A field that no code reads by name, or a variant that no code names where it could make
/// one. The types have the last word ([observe]).
pub(crate) struct Candidate {
    pub adt: DefId,
    pub member: Unused,
    pub diagnostic: (String, Diagnostic),
}

pub(crate) enum Unused {
    Field(String),
    Variant(String),
}

impl Session<'_> {
    /// What nothing in the project uses. Worked out once for a request.
    pub(crate) fn dead_code(&mut self) -> Arc<Findings> {
        if let Some(found) = &self.dead {
            return found.clone();
        }
        let found = Arc::new(self.find_dead_code().unwrap_or_default());
        self.dead = Some(found.clone());
        found
    }

    /// `None` while some file cannot be read whole, or has an error.
    fn find_dead_code(&mut self) -> Option<Findings> {
        let allowed = |code: &Code| {
            matches!(self.ws.manifest.lints.get(code.as_str()), Some(crate::LintLevel::Allow))
        };
        if CODES.iter().all(allowed) {
            return None;
        }
        let paths: Vec<String> = self
            .paths()
            .into_iter()
            .filter(|p| {
                (p.starts_with("src/") || p.starts_with("examples/")) && p.ends_with(".ebe")
            })
            .collect();
        let mut files = Vec::with_capacity(paths.len());
        // the files that changed, which are read side by side: it is most of the work
        let mut changed = Vec::new();
        for path in paths {
            let (text, hash) = self.text(&path)?;
            let known = self.speculative.is_none().then(|| self.st.dead_facts.get(&path)).flatten();
            match known {
                Some((was, facts)) if *was == hash => files.push((path, facts.clone())),
                _ => {
                    let parsed = self.parse(&path)?;
                    if parsed.failed || !parsed.parse.errors.is_empty() {
                        return None;
                    }
                    changed.push((path, hash, text, parsed));
                }
            }
        }
        let mut read = crate::par::map(&changed, |(_, _, text, parsed)| {
            facts::read(text, &parsed.parse.syntax())
        });
        for ((path, ..), facts) in changed.iter().zip(&mut read) {
            facts.number(self.st.dead_facts.get(path).map(|(_, old)| &**old));
        }
        for ((path, hash, ..), facts) in changed.into_iter().zip(read) {
            let facts = Arc::new(facts);
            if self.speculative.is_none() {
                self.st.dead_facts.insert(path.clone(), (hash, facts.clone()));
            }
            files.push((path, facts));
        }
        // in one order, whichever were already read
        files.sort_by(|a, b| a.0.cmp(&b.0));
        let shape: Vec<(String, u64)> =
            files.iter().map(|(path, facts)| (path.clone(), facts.shape)).collect();
        let known = self
            .st
            .dead_project
            .as_ref()
            .filter(|(was, _)| *was == shape && self.speculative.is_none());
        let project = match known {
            Some((_, project)) => project.clone(),
            None => {
                let project = Arc::new(Project::of(&files));
                if self.speculative.is_none() {
                    self.st.dead_project = Some((shape, project.clone()));
                }
                project
            }
        };
        let mut found = Findings::new();
        let mut candidates = Vec::new();
        for (index, (path, _)) in files.iter().enumerate() {
            if !path.starts_with("src/") {
                continue;
            }
            self.report(index, &files, &project, &mut found, &mut candidates);
        }
        // A misspelt or broken use is not a use, so nothing is called unused while there is
        // an error. Asked only when there is something to say.
        if found.is_empty() && candidates.is_empty() {
            return Some(found);
        }
        let paths: Vec<String> = files.iter().map(|(path, _)| path.clone()).collect();
        let checked = self.without_errors(&paths)?;
        for (path, diagnostic) in self.unread(checked, candidates, &project.exposed) {
            found.entry(path).or_default().push(diagnostic);
        }
        Some(found)
    }

    /// The checked files of the project, or `None` if anything of it is reported as an error,
    /// apart from the lint levels.
    fn without_errors(&mut self, paths: &[String]) -> Option<Vec<(String, Arc<Checked>)>> {
        let error = |d: &Diagnostic| d.severity == Severity::Error;
        let packages = self.packages();
        if packages.conflicts.values().flatten().any(|d| d.severity == Severity::Error) {
            return None;
        }
        let mut files = Vec::new();
        for path in paths {
            if let Some(id) = self.file_id(path)
                && let Some(scope) = packages.env.scope_of(id)
                && scope.diagnostics.iter().any(|(f, d)| *f == id && error(d))
            {
                return None;
            }
            if !packages.active_paths.contains(path) {
                continue;
            }
            let (checked, _) = self.checked(path)?;
            if checked.diagnostics.iter().any(error)
                || self.dangling_across_calls(path, &checked).iter().any(error)
            {
                return None;
            }
            files.push((path.clone(), checked));
        }
        Some(files)
    }

    fn report(
        &mut self,
        index: usize,
        files: &[(String, Arc<Facts>)],
        project: &Project,
        found: &mut Findings,
        candidates: &mut Vec<Candidate>,
    ) {
        let (path, facts) = (files[index].0.as_str(), &*files[index].1);
        let Some(file) = self.file_id(path) else { return };
        // a file made from an OpenAPI specification is nobody's to tidy up
        if self.st.openapi_origins.contains_key(&file) {
            return;
        }
        let live = &project.live[index];
        let interesting = facts.items.iter().zip(live).any(|(item, live)| {
            !live
                || match item.kind {
                    Kind::Struct => {
                        item.members.iter().any(|f| !project.read(files, facts, &f.name))
                    }
                    Kind::Enum => {
                        item.members.iter().any(|v| !project.value(files, Some(facts), &v.name))
                    }
                    _ => false,
                }
        });
        if !interesting {
            return;
        }
        // what this target compiles of the file
        let Some(items) = self.items(path) else { return };
        let declared: HashMap<Span, usize> =
            items.tree.defs.iter().enumerate().map(|(i, d)| (d.name_span, i)).collect();
        for (item, live) in facts.items.iter().zip(live) {
            let Some(&position) = declared.get(&item.span) else { continue };
            let name = item.name.as_str();
            if !live {
                let of_dead_type = item.owner_key.is_some_and(|o| {
                    project.types.contains(&o) && !project.live_types.contains(&o)
                });
                if item.kind == Kind::ImplMember || of_dead_type || name.starts_with('_') {
                    continue;
                }
                let message = format!(
                    "{} `{name}` is never used; remove it, or name it `_{name}` to keep it",
                    item.kind.word()
                );
                found.entry(path.to_string()).or_default().push(warning(
                    Code::DeadCode,
                    item.span,
                    message,
                    name,
                    files,
                ));
                continue;
            }
            if item.opaque || project.opaque(name) {
                continue;
            }
            match (&items.tree.defs[position].kind, item.kind) {
                (DefKind::Enum(decl), Kind::Enum) => {
                    if project.numbered(name) {
                        continue;
                    }
                    let adt = DefId { file, index: items.tree.def_index(position) };
                    for variant in &item.members {
                        let Some(declared) = decl.variants.iter().find(|v| v.name == variant.name)
                        else {
                            continue;
                        };
                        if variant.marked
                            || variant.name.starts_with('_')
                            || project.value(files, Some(facts), &variant.name)
                            || project.conditional_try && declared.fields.len() == 1
                        {
                            continue;
                        }
                        let message = format!(
                            "variant `{v}` of `{name}` is never constructed; remove it, or name it `_{v}` \
                             to keep it",
                            v = variant.name
                        );
                        let diagnostic = warning(
                            Code::UnusedVariant,
                            variant.span,
                            message,
                            &variant.name,
                            files,
                        );
                        candidates.push(Candidate {
                            adt,
                            member: Unused::Variant(variant.name.clone()),
                            diagnostic: (path.to_string(), diagnostic),
                        });
                    }
                }
                (DefKind::Struct(decl), Kind::Struct) => {
                    // code this target leaves out may format or compare the struct
                    let elsewhere = project.conditional.names(name)
                        || item.members.iter().any(|f| project.conditional.names(&f.name));
                    if project.updated.contains(name) || elsewhere {
                        continue;
                    }
                    let adt = DefId { file, index: items.tree.def_index(position) };
                    for field in &item.members {
                        if field.marked
                            || field.name.starts_with('_')
                            || project.read(files, facts, &field.name)
                            || !decl.fields.iter().any(|f| f.name == field.name)
                        {
                            continue;
                        }
                        let message = format!(
                            "field `{f}` of `{name}` is never read; remove it, or name it `_{f}` to keep it",
                            f = field.name
                        );
                        let diagnostic =
                            warning(Code::UnusedField, field.span, message, &field.name, files);
                        candidates.push(Candidate {
                            adt,
                            member: Unused::Field(field.name.clone()),
                            diagnostic: (path.to_string(), diagnostic),
                        });
                    }
                }
                _ => {}
            }
        }
    }
}

/// A warning with the edit that renames the item to `_name`, when nothing else in the
/// project writes the name, so that the edit breaks nothing.
fn warning(
    code: Code,
    span: Span,
    message: String,
    name: &str,
    files: &[(String, Arc<Facts>)],
) -> Diagnostic {
    let mut diagnostic = Diagnostic::warning(code, span, message);
    // gathered here and not ahead of time: a project has few warnings, and many names
    let written = files.iter().any(|(_, facts)| {
        facts.always.names(name)
            || facts.read.contains(name)
            || facts.values.contains(name)
            || facts.items.iter().any(|item| item.mentions.names(name))
    });
    if !written {
        diagnostic = diagnostic.with_data(DiagData {
            name: Some(name.to_string()),
            span: Some(span),
            edits: vec![((span.0, span.0), "_".to_string())],
            ..Default::default()
        });
    }
    diagnostic
}

/// What the files of the project say together.
/// What the files say together, apart from where they say it.
pub(crate) struct Project {
    /// For each file, whether something that always runs leads to each of its items.
    live: Vec<Vec<bool>>,
    /// By `Names::key`, as `types` is.
    live_types: Keys,
    /// The names of the types the project declares.
    types: Keys,
    /// What is constructed by a name that an import gave another.
    aliased: HashSet<String>,
    updated: HashSet<String>,
    /// The types whose values code that cannot be seen may read or make: those a library
    /// shows its users, and those that go to C or are read as memory.
    exposed: HashSet<String>,
    numbered: HashSet<String>,
    conditional: Mentions,
    conditional_try: bool,
}

impl Project {
    // Asked of each file in turn and not gathered into one set: there are few questions,
    // most are answered by the file that asks, and the names are many.
    fn read(&self, files: &[(String, Arc<Facts>)], own: &Facts, name: &str) -> bool {
        let key = Names::key(name);
        own.read.has(key) || files.iter().any(|(_, facts)| facts.read.has(key))
    }

    fn value(&self, files: &[(String, Arc<Facts>)], own: Option<&Facts>, name: &str) -> bool {
        let key = Names::key(name);
        own.is_some_and(|facts| facts.values.has(key))
            || files.iter().any(|(_, facts)| facts.values.has(key))
            || self.aliased.contains(name)
    }

    fn opaque(&self, name: &str) -> bool {
        self.exposed.contains(name)
    }

    fn numbered(&self, name: &str) -> bool {
        // through `Self`, an alias or a type parameter the enum cannot be told
        self.numbered.contains(name)
            || self.numbered.iter().any(|n| !self.types.contains(&Names::key(n)))
    }

    fn of(files: &[(String, Arc<Facts>)]) -> Project {
        // A project with no program of its own is a library, whose users the compiler
        // cannot see.
        let library = !files.iter().any(|(path, facts)| {
            path.strip_prefix("src/").is_some_and(|rest| !rest.contains('/'))
                && !workspace::is_test_file(path)
                && facts
                    .items
                    .iter()
                    .any(|i| i.kind == Kind::Fn && i.name == "main" && i.owner.is_none())
        });
        let items: Vec<&Item> = files.iter().flat_map(|(_, f)| f.items.iter()).collect();
        let mut project = Project {
            live: files.iter().map(|(_, facts)| vec![false; facts.items.len()]).collect(),
            live_types: Keys::default(),
            types: items.iter().filter(|i| i.kind.is_type()).map(|i| i.key).collect(),
            aliased: HashSet::new(),
            updated: HashSet::new(),
            exposed: HashSet::new(),
            numbered: HashSet::new(),
            conditional: Mentions::default(),
            conditional_try: false,
        };
        let mut used = Mentions::default();
        let mut aliases = Vec::new();
        for (_, facts) in files {
            used.extend(&facts.always);
            project.updated.extend(facts.updated.iter().cloned());
            project.exposed.extend(facts.raw.iter().cloned());
            project.numbered.extend(facts.numbered.iter().cloned());
            aliases.extend(facts.aliases.iter());
            project.conditional.extend(&facts.conditional);
            project.conditional_try |= facts.conditional_try;
        }
        for item in &items {
            if library && item.public {
                project.exposed.extend(item.signature.iter().cloned());
            }
        }
        for (alias, of) in &aliases {
            if project.value(files, None, alias) {
                project.aliased.insert(of.clone());
            }
        }
        let traits: HashSet<&str> =
            items.iter().filter(|i| i.kind == Kind::Trait).map(|i| i.name.as_str()).collect();
        let mut live_traits: HashSet<&str> = HashSet::new();
        let mut waiting: Vec<(usize, usize, &Item)> = files
            .iter()
            .enumerate()
            .flat_map(|(f, (_, facts))| {
                facts.items.iter().enumerate().map(move |(i, item)| (f, i, item))
            })
            .collect();
        loop {
            for (alias, of) in &aliases {
                if used.names(alias) {
                    used.bare.insert(of);
                }
            }
            let before = waiting.len();
            waiting.retain(|&(file, position, item)| {
                let key = item.key;
                let owner_live = item
                    .owner_key
                    .is_none_or(|o| !project.types.contains(&o) || project.live_types.contains(&o));
                let named = || used.bare.has(key) || used.path.has(key);
                let called = || used.member.has(key) || used.path.has(key);
                let is_used = item.root
                    || (library && item.public && item.kind != Kind::ImplMember)
                    || match item.kind {
                        Kind::Method => owner_live && called(),
                        Kind::ImplMember => {
                            owner_live
                                && item
                                    .of_trait
                                    .as_deref()
                                    .is_none_or(|t| !traits.contains(t) || live_traits.contains(t))
                        }
                        Kind::Const if item.owner.is_some() => owner_live && called(),
                        Kind::Trait => {
                            named()
                                || item
                                    .methods
                                    .iter()
                                    .any(|m| used.member.contains(m) || used.path.contains(m))
                        }
                        _ => named(),
                    };
                if !is_used {
                    return true;
                }
                used.extend(&item.mentions);
                project.live[file][position] = true;
                if item.kind.is_type() {
                    project.live_types.insert(item.key);
                }
                if item.kind == Kind::Trait {
                    live_traits.insert(item.name.as_str());
                }
                false
            });
            if waiting.len() == before {
                return project;
            }
        }
    }
}
