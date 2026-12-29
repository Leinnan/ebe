//! Symbol references that do not need type checking: declaration names and names in type
//! position. Together with the references recorded by the checker these drive hover,
//! go-to-definition and semantic tokens.

use std::collections::HashMap;

use ebe_syntax::ast::{self, AstNode};
use ebe_syntax::{SyntaxKind, SyntaxNode};

use crate::check::{IdeRef, Symbol};
use crate::item_tree::span;
use crate::scope::{Env, Resolver};
use crate::ty::{DefId, FileId, Span, primitive_type};

fn generics_in_scope(node: &SyntaxNode) -> Vec<String> {
    let mut out = Vec::new();
    for anc in node.ancestors() {
        if matches!(
            anc.kind(),
            SyntaxKind::FN
                | SyntaxKind::IMPL
                | SyntaxKind::STRUCT
                | SyntaxKind::ENUM
                | SyntaxKind::TRAIT
        ) {
            for child in anc.children() {
                if let Some(gp) = ast::GenericParams::cast(child) {
                    out.extend(gp.params().filter_map(|p| p.name()).map(|n| n.text()));
                }
            }
        }
    }
    out
}

pub fn static_refs(file: FileId, source: &ast::SourceFile, env: &Env) -> Vec<IdeRef> {
    let mut out = Vec::new();
    let Some(scope) = env.scope_for_file(file) else { return out };
    let resolver = Resolver::for_file(env, scope, file);
    let by_span: HashMap<Span, DefId> =
        env.file_definitions(file).map(|(id, info)| (info.name_span, *id)).collect();
    fn push_ref(out: &mut Vec<IdeRef>, span: Span, symbol: Symbol, decl: bool) {
        out.push(IdeRef { span, symbol, detail: None, decl, shorthand: false });
    }

    for node in source.syntax().descendants() {
        match node.kind() {
            SyntaxKind::NAME => {
                let Some(parent) = node.parent() else { continue };
                let nspan = span(node.text_range());
                match parent.kind() {
                    SyntaxKind::FN
                    | SyntaxKind::STRUCT
                    | SyntaxKind::ENUM
                    | SyntaxKind::CONST
                    | SyntaxKind::STATIC
                    | SyntaxKind::TYPE_ALIAS
                    | SyntaxKind::TRAIT => {
                        if let Some(id) = by_span.get(&nspan) {
                            push_ref(&mut out, nspan, Symbol::Def(*id), true);
                        }
                    }
                    SyntaxKind::GENERIC_PARAM => push_ref(&mut out, nspan, Symbol::TypeParam, true),
                    SyntaxKind::VARIANT => {
                        // enum name is the NAME child of the enclosing ENUM
                        let enum_node = parent.ancestors().find(|a| a.kind() == SyntaxKind::ENUM);
                        let enum_id = enum_node
                            .and_then(|e| e.children().find(|c| c.kind() == SyntaxKind::NAME))
                            .and_then(|n| by_span.get(&span(n.text_range())).copied());
                        if let Some(id) = enum_id {
                            let name = node.text().to_string();
                            if let Some(idx) = env
                                .adt(id)
                                .and_then(|a| a.variants().iter().position(|v| v.name == name))
                            {
                                push_ref(&mut out, nspan, Symbol::Variant(id, idx as u32), true);
                            }
                        }
                    }
                    SyntaxKind::FIELD => {
                        let owner = parent
                            .ancestors()
                            .find(|a| matches!(a.kind(), SyntaxKind::STRUCT | SyntaxKind::ENUM));
                        let variant_name = parent
                            .ancestors()
                            .find(|a| a.kind() == SyntaxKind::VARIANT)
                            .and_then(|v| v.children().find(|c| c.kind() == SyntaxKind::NAME))
                            .map(|n| n.text().to_string());
                        let owner_id = owner
                            .and_then(|o| o.children().find(|c| c.kind() == SyntaxKind::NAME))
                            .and_then(|n| by_span.get(&span(n.text_range())).copied());
                        if let Some(adt) = owner_id.and_then(|id| env.adt(id)) {
                            let variant = variant_name
                                .and_then(|v| adt.variants().iter().position(|x| x.name == v))
                                .map(|v| v as u32);
                            let name = node.text().to_string();
                            if let Some(idx) =
                                adt.fields(variant).iter().position(|f| f.name == name)
                            {
                                let field = &adt.fields(variant)[idx];
                                out.push(IdeRef {
                                    span: nspan,
                                    symbol: Symbol::Field(adt.id, variant, idx as u32),
                                    detail: Some(format!(
                                        "{}: {}",
                                        field.name,
                                        env.display(&field.ty, &adt.generics)
                                    )),
                                    decl: true,
                                    shorthand: false,
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
            // a type, or the trait of a bound
            SyntaxKind::PATH_TYPE | SyntaxKind::TYPE_BOUND => {
                let Some(path) = node.children().find_map(ast::Path::cast) else { continue };
                let segs: Vec<(String, Span)> = path
                    .segments()
                    .filter_map(|s| {
                        let text = s.text()?;
                        let sp = match s.name_ref() {
                            Some(n) => span(n.syntax().text_range()),
                            None => span(s.syntax().text_range()),
                        };
                        Some((text, sp))
                    })
                    .collect();
                let Some((last, last_span)) = segs.last().cloned() else { continue };
                if segs.len() == 1 {
                    if generics_in_scope(&node).contains(&last) {
                        push_ref(&mut out, last_span, Symbol::TypeParam, false);
                        continue;
                    }
                    if last == "Self" {
                        continue;
                    }
                    if primitive_type(&last).is_some() && resolver.type_named(&last).is_none() {
                        push_ref(&mut out, last_span, Symbol::Primitive, false);
                        continue;
                    }
                }
                let names: Vec<String> = segs.iter().map(|s| s.0.clone()).collect();
                if let Ok(id) = resolver.resolve_type_path(&names) {
                    push_ref(&mut out, last_span, Symbol::Def(id), false);
                    let (pkg, used) = resolver.package_prefix(&names);
                    if let Some(pkg) = pkg {
                        for (_, sp) in &segs[..used.min(segs.len() - 1)] {
                            push_ref(&mut out, *sp, Symbol::Package(pkg.clone()), false);
                        }
                    }
                }
            }
            SyntaxKind::USE_TREE => {
                let Some(tree) = ast::UseTree::cast(node.clone()) else { continue };
                if tree.list().is_some() {
                    continue;
                }
                let Some(path) = tree.path() else { continue };
                let Some(last) = path.segments().last() else { continue };
                let Some(name) = last.text() else { continue };
                let local = tree.alias().map(|a| a.text()).unwrap_or(name);
                let Some(import) = env.import(file, &local) else { continue };
                let sp = span(last.syntax().text_range());
                if let Some(pkg) = &import.package {
                    push_ref(&mut out, sp, Symbol::Package(pkg.clone()), false);
                } else if let Some(id) = import.ty.or(import.value) {
                    push_ref(&mut out, sp, Symbol::Def(id), false);
                }
            }
            _ => {}
        }
    }
    out
}
