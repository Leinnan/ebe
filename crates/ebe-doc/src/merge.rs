//! One description out of several, each made on another system: what `#[cfg(..)]` keeps
//! differs, so a package of one may have items another lacks. The merged description has
//! everything any of them has, and an item that only some have says which.

use std::collections::BTreeSet;

use ebe_doc_model::{DocImpl, DocItem, DocKind, DocPackage, Docs};

/// A description and the system it was made on: `linux-x86_64`.
pub type Part = (String, Docs);

/// Everything the parts describe. Where they differ the first part's text wins: a constant
/// whose value depends on the system shows the first one's.
pub fn merge(parts: &[Part]) -> Docs {
    let Some((_, first)) = parts.first() else {
        return Docs {
            name: String::new(),
            version: None,
            libraries: Vec::new(),
            packages: Vec::new(),
            warnings: Vec::new(),
        };
    };
    let all: Vec<&str> = parts.iter().map(|(target, _)| target.as_str()).collect();
    let mut out = first.clone();
    for (_, docs) in &parts[1..] {
        for library in &docs.libraries {
            if !out.libraries.iter().any(|l| l.name == library.name) {
                out.libraries.push(library.clone());
            }
        }
        for package in &docs.packages {
            match out.packages.iter_mut().find(|p| p.path == package.path) {
                Some(mine) => merge_package(mine, package),
                None => out.packages.push(package.clone()),
            }
        }
    }
    out.packages.sort_by(|a, b| a.path.cmp(&b.path));
    // who has what, now that everything is in
    for package in &mut out.packages {
        for item in &mut package.items {
            let has = |docs: &Docs, check: &dyn Fn(&DocItem) -> bool| {
                docs.packages
                    .iter()
                    .find(|p| p.path == package.path)
                    .is_some_and(|p| p.items.iter().any(check))
            };
            let key = (item.kind, item.name.clone());
            item.platforms =
                only_on(&all, parts, |docs| has(docs, &|i| (i.kind, i.name.clone()) == key));
            for method in &mut item.methods {
                let name = method.name.clone();
                method.platforms = only_on(&all, parts, |docs| {
                    has(docs, &|i| {
                        (i.kind, i.name.clone()) == key && i.methods.iter().any(|m| m.name == name)
                    })
                });
            }
        }
    }
    out
}

/// The systems of the parts `has` says yes for, or nothing when it says yes for all.
fn only_on(all: &[&str], parts: &[Part], has: impl Fn(&Docs) -> bool) -> Vec<String> {
    let on: Vec<String> =
        parts.iter().filter(|(_, docs)| has(docs)).map(|(target, _)| target.clone()).collect();
    if on.len() == all.len() { Vec::new() } else { on }
}

fn merge_package(mine: &mut DocPackage, other: &DocPackage) {
    if mine.doc.is_none() {
        mine.doc = other.doc.clone();
    }
    for file in &other.files {
        match mine.files.iter_mut().find(|f| f.path == file.path) {
            Some(f) => f.generated |= file.generated,
            None => mine.files.push(file.clone()),
        }
    }
    mine.files.sort_by(|a, b| a.path.cmp(&b.path));
    for item in &other.items {
        match mine.items.iter_mut().find(|i| i.kind == item.kind && i.name == item.name) {
            Some(i) => merge_item(i, item),
            None => mine.items.push(item.clone()),
        }
    }
    mine.items
        .sort_by(|a, b| a.name.cmp(&b.name).then(kind_order(a.kind).cmp(&kind_order(b.kind))));
}

fn kind_order(kind: DocKind) -> u8 {
    kind as u8
}

fn merge_item(mine: &mut DocItem, other: &DocItem) {
    for cfg in &other.cfg {
        if !mine.cfg.contains(cfg) {
            mine.cfg.push(cfg.clone());
        }
    }
    for method in &other.methods {
        if !mine.methods.iter().any(|m| m.name == method.name) {
            mine.methods.push(method.clone());
        }
    }
    merge_impls(&mut mine.impls, &other.impls);
    merge_impls(&mut mine.implementors, &other.implementors);
}

fn merge_impls(mine: &mut Vec<DocImpl>, other: &[DocImpl]) {
    let text = |imp: &DocImpl| imp.signature.iter().map(|p| p.text.as_str()).collect::<String>();
    let known: BTreeSet<String> = mine.iter().map(text).collect();
    mine.extend(other.iter().filter(|imp| !known.contains(&text(imp))).cloned());
}
