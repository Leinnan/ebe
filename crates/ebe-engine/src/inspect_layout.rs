//! How types lie in memory, described for tools: the editor's hover, `ebe inspect layout`,
//! the `inspect_layout` MCP tool and the `ebe/typeLayout` request all show what [`Describer`]
//! works out, from the same `Layouts` the code generators use.

use std::collections::{BTreeSet, HashMap};

use ebe_inspect_model::layout::{
    BestOrder, ElementLayout, FieldLayout, Hole, LayoutKind, LayoutQuery, LayoutSort, LayoutState,
    OrderFixed, OtherPointer, PaddingSummary, TagLayout, TypeLayout, VariantLayout, sort_layouts,
};
use ebe_inspect_model::{InspectScope, RuleViolation};
use ebe_mir::mono::needs_drop;
use ebe_sema::Symbol;
use ebe_sema::layout::{Layout, LayoutStatus, Layouts, TAG_SIZE, layout_status, shared_with_c};
use ebe_sema::scope::{AdtDef, AdtKind, Env, FieldDef, Resolver, TyCx};
use ebe_sema::ty::{DefId, Span, Ty};
use ebe_syntax::AstNode;

use crate::inspect::{InspectRules, LineIndex, build_symbol_ids, glob_match, pkg_prefix};
use crate::{Engine, Session, View};

/// Describes layouts against one set of packages.
pub struct Describer<'a> {
    env: &'a Env,
    layouts: Layouts<'a>,
    other: Layouts<'a>,
    /// The structs C code has its own declaration of, by the package that declares the
    /// functions of C, worked out when first asked for.
    shared_with_c: HashMap<String, BTreeSet<DefId>>,
}

/// The pointer size to compare with: the other of the two Ebe builds for.
fn other_pointer_bytes(ptr: u64) -> u64 {
    if ptr == 8 { 4 } else { 8 }
}

impl<'a> Describer<'a> {
    pub fn new(env: &'a Env) -> Self {
        let layouts = Layouts::new(env);
        let other = Layouts::with_pointer_bytes(env, other_pointer_bytes(layouts.pointer_bytes()));
        Describer { env, layouts, other, shared_with_c: HashMap::new() }
    }

    /// The layout of a struct or enum as it is declared, its own type parameters standing
    /// for themselves.
    pub fn definition(&mut self, id: DefId) -> Option<TypeLayout> {
        let def = self.env.adt(id)?;
        let ty = Ty::Adt(id, (0..def.generics.len() as u32).map(Ty::Param).collect());
        Some(self.describe(&ty, &def.generics, &def.maybe_unsized))
    }

    /// The layout of a type. `generics` names the type parameters in scope where the type
    /// was written, and `unsized_params` says which of them a `dyn` type may stand in for.
    pub fn describe(&mut self, ty: &Ty, generics: &[String], unsized_params: &[u32]) -> TypeLayout {
        let env = self.env;
        let normal;
        let ty = if ty.has_proj() {
            normal = ebe_sema::traits::normalize(env, &[], None, ty);
            &normal
        } else {
            ty
        };
        let mut out = TypeLayout {
            name: env.display(ty, generics),
            kind: match ty {
                Ty::Adt(id, _) if env.adt(*id).is_some_and(AdtDef::is_enum) => LayoutKind::Enum,
                Ty::Adt(..) => LayoutKind::Struct,
                Ty::Array(..) => LayoutKind::Array,
                Ty::Ref(..) | Ty::Ptr(_) | Ty::FnPtr(..) | Ty::Str | Ty::Slice(..) => {
                    LayoutKind::Pointer
                }
                _ => LayoutKind::Primitive,
            },
            pointer_bytes: self.layouts.pointer_bytes(),
            ..TypeLayout::default()
        };
        let def = match ty {
            Ty::Adt(id, _) => env.adt(*id),
            _ => None,
        };
        if let Some(def) = def {
            out.order_fixed = self.order_fixed(def);
        }
        match layout_status(env, ty, unsized_params) {
            LayoutStatus::Known => {}
            LayoutStatus::DependsOn(params) => {
                let name =
                    |i: &u32| generics.get(*i as usize).cloned().unwrap_or_else(|| format!("T{i}"));
                out.status = LayoutState::DependsOn { params: params.iter().map(name).collect() };
                self.name_fields(&mut out, ty, generics);
                return out;
            }
            LayoutStatus::Unknown(why) => {
                out.status = LayoutState::Unknown { reason: why.reason().to_string() };
                self.name_fields(&mut out, ty, generics);
                return out;
            }
        }
        let layout = self.layouts.of(ty);
        out.size = layout.size;
        out.align = layout.align;
        out.is_copy = env.is_copy(ty);
        out.needs_drop = needs_drop(ty, env);
        let other = self.other.of(ty);
        if other != layout {
            out.other_pointer = Some(OtherPointer {
                pointer_bytes: self.other.pointer_bytes(),
                size: other.size,
                align: other.align,
            });
        }
        match ty {
            Ty::Array(elem, count) => {
                out.element = Some(ElementLayout {
                    ty: env.display(elem, generics),
                    size: self.layouts.of(elem).size,
                    count: *count,
                });
            }
            Ty::Adt(_, targs) => {
                let Some(def) = def else { return out };
                let offsets = self.layouts.adt(ty).offsets.clone();
                match &def.kind {
                    AdtKind::Struct(fields) => {
                        let places = offsets.first().map(Vec::as_slice).unwrap_or(&[]);
                        out.fields = self.fields(fields, places, targs, generics);
                        close_gaps(&mut out.fields, layout.size);
                        out.padding = padding_of(None, &out.fields);
                        let best = best_order(&out.fields, layout.align);
                        if best.size < layout.size {
                            out.padding.avoidable = layout.size - best.size;
                            out.best_order = Some(best);
                        }
                    }
                    AdtKind::Enum(variants) if variants.is_empty() => {}
                    AdtKind::Enum(variants) => {
                        for (variant, places) in variants.iter().zip(&offsets) {
                            let mut fields = self.fields(&variant.fields, places, targs, generics);
                            let end = fields.last().map_or(TAG_SIZE, |f| f.offset + f.size);
                            close_gaps(&mut fields, end);
                            out.variants.push(VariantLayout {
                                name: variant.name.clone(),
                                size: end,
                                fields,
                            });
                        }
                        // the padding of an enum is that of the variant that needs the most room
                        let largest = out.variants.iter().rev().max_by_key(|v| v.size).cloned();
                        let mut tag = TagLayout { offset: 0, size: TAG_SIZE, padding_after: 0 };
                        if let Some(mut largest) = largest {
                            close_gaps(&mut largest.fields, layout.size);
                            let first = largest.fields.first().map_or(layout.size, |f| f.offset);
                            tag.padding_after = first - TAG_SIZE;
                            out.padding = padding_of(Some(&tag), &largest.fields);
                        }
                        out.tag = Some(tag);
                    }
                }
            }
            _ => {}
        }
        out
    }

    fn fields(
        &mut self,
        fields: &[FieldDef],
        offsets: &[u64],
        targs: &[Ty],
        generics: &[String],
    ) -> Vec<FieldLayout> {
        let env = self.env;
        fields
            .iter()
            .zip(offsets)
            .map(|(field, offset)| {
                let ty = field.ty.subst(targs);
                let layout = self.layouts.of(&ty);
                FieldLayout {
                    name: field.name.clone(),
                    ty: env.display(&ty, generics),
                    offset: *offset,
                    size: layout.size,
                    align: layout.align,
                    padding_after: 0,
                }
            })
            .collect()
    }

    /// The fields of a type whose layout is not known, with their names and types only:
    /// enough to show its declaration.
    fn name_fields(&mut self, out: &mut TypeLayout, ty: &Ty, generics: &[String]) {
        let env = self.env;
        let Ty::Adt(id, targs) = ty else { return };
        let Some(def) = env.adt(*id) else { return };
        let named = |fields: &[FieldDef]| -> Vec<FieldLayout> {
            fields
                .iter()
                .map(|f| FieldLayout {
                    name: f.name.clone(),
                    ty: env.display(&f.ty.subst(targs), generics),
                    ..FieldLayout::default()
                })
                .collect()
        };
        match &def.kind {
            AdtKind::Struct(fields) => out.fields = named(fields),
            AdtKind::Enum(variants) => {
                out.variants = variants
                    .iter()
                    .map(|v| VariantLayout {
                        name: v.name.clone(),
                        size: 0,
                        fields: named(&v.fields),
                    })
                    .collect();
            }
        }
    }

    /// Why the fields of a struct have to stay in the order they are in.
    pub fn order_fixed(&mut self, def: &AdtDef) -> Option<OrderFixed> {
        if def.is_enum() {
            return None;
        }
        if def.keep_order {
            return Some(OrderFixed::KeepOrder);
        }
        if def.simd {
            return Some(OrderFixed::Simd);
        }
        if def.reflect {
            return Some(OrderFixed::Reflect);
        }
        let env = self.env;
        let scope = env.scope_of(def.id.file)?;
        let shared = self
            .shared_with_c
            .entry(scope.path.clone())
            .or_insert_with(|| shared_with_c(env, scope));
        shared.contains(&def.id).then_some(OrderFixed::Extern)
    }
}

/// Set each field's `padding_after` from where the next one starts, and the last one's from
/// where the value ends.
fn close_gaps(fields: &mut [FieldLayout], end: u64) {
    for i in 0..fields.len() {
        let next = fields.get(i + 1).map_or(end, |f| f.offset);
        let field = &mut fields[i];
        field.padding_after = next.saturating_sub(field.offset + field.size);
    }
}

fn padding_of(tag: Option<&TagLayout>, fields: &[FieldLayout]) -> PaddingSummary {
    let mut holes = Vec::new();
    if let Some(tag) = tag
        && tag.padding_after > 0
    {
        holes.push(Hole { after: None, offset: tag.offset + tag.size, size: tag.padding_after });
    }
    for field in fields.iter().filter(|f| f.padding_after > 0) {
        holes.push(Hole {
            after: Some(field.name.clone()),
            offset: field.offset + field.size,
            size: field.padding_after,
        });
    }
    PaddingSummary { total: holes.iter().map(|h| h.size).sum(), avoidable: 0, holes }
}

/// The order of fields that wastes the least, by name.
fn best_order(fields: &[FieldLayout], align: u64) -> BestOrder {
    let places: Vec<Layout> =
        fields.iter().map(|f| Layout { size: f.size, align: f.align }).collect();
    let best = ebe_sema::layout::best_order(&places, align);
    BestOrder {
        fields: best.order.iter().map(|i| fields[*i as usize].name.clone()).collect(),
        size: best.size,
    }
}

/// The byte a line and a column (both from 1, the column in characters) are at.
fn offset_of(text: &str, line: u32, column: u32) -> Option<u32> {
    let mut start = 0;
    for _ in 1..line {
        start += text[start..].find('\n')? + 1;
    }
    if line == 0 || start > text.len() {
        return None;
    }
    let rest = text[start..].lines().next().unwrap_or("");
    let within =
        rest.char_indices().nth(column.saturating_sub(1) as usize).map_or(rest.len(), |(at, _)| at);
    Some((start + within) as u32)
}

/// The reference under `offset`: the narrowest one, as a hover picks it.
fn ref_at(refs: &[ebe_sema::IdeRef], offset: u32) -> Option<&ebe_sema::IdeRef> {
    refs.iter()
        .filter(|r| r.span.0 <= offset && offset <= r.span.1)
        .min_by_key(|r| r.span.1 - r.span.0)
}

/// What a query found: a declaration, or a type written or inferred somewhere.
enum Found {
    Definition(DefId),
    Type(Ty, Vec<String>),
}

impl Session<'_> {
    /// The layouts a query asks for.
    pub fn inspect_layout(&mut self, query: &LayoutQuery) -> Result<Vec<TypeLayout>, String> {
        let packages = self.packages();
        let env = packages.env.clone();
        let mut describer = Describer::new(&env);
        if let Some(text) = query.ty.as_deref() {
            let found = self.find_type(&env, text.trim(), query.file.as_deref())?;
            return Ok(found.into_iter().map(|f| self.describe_found(&mut describer, f)).collect());
        }
        if let Some(file) = query.file.as_deref() {
            let logical = self.normalize_logical(file);
            let offset =
                match (query.offset, query.line) {
                    (Some(offset), _) => offset,
                    (None, Some(line)) => {
                        let (text, _) = self
                            .text(&logical)
                            .ok_or_else(|| format!("source file `{logical}` not found"))?;
                        offset_of(&text, line, query.column.unwrap_or(1))
                            .ok_or_else(|| format!("`{logical}` has no line {line}"))?
                    }
                    (None, None) => return Err(
                        "`file` needs a place: an `offset` in bytes, or a `line` and a `column`"
                            .to_string(),
                    ),
                };
            let found = self.type_at(&env, &logical, offset).ok_or_else(|| {
                format!("nothing with a type at byte offset {offset} in `{logical}`")
            })?;
            return Ok(vec![self.describe_found(&mut describer, found)]);
        }
        if query.scope == InspectScope::All {
            self.require_all_core();
        }
        let mut ids = Vec::new();
        for scope in env.scopes() {
            for &id in scope.adts.keys() {
                if scope.test_files.contains(&id.file) {
                    continue;
                }
                if self.logical_of(id.file).is_some_and(|logical| query.scope.wants(&logical)) {
                    ids.push(id);
                }
            }
        }
        let mut out: Vec<TypeLayout> = ids
            .into_iter()
            .map(|id| self.describe_found(&mut describer, Found::Definition(id)))
            .collect();
        sort_layouts(&mut out, query.sort);
        if let Some(limit) = query.limit {
            out.truncate(limit);
        }
        Ok(out)
    }

    /// What the layouts of the types of `scope` have against the rules of `[inspect.rules]`:
    /// a type larger than its budget, a struct with more avoidable padding than allowed.
    pub(crate) fn layout_violations(
        &mut self,
        rules: &InspectRules,
        scope: InspectScope,
    ) -> Vec<RuleViolation> {
        if rules.max_avoidable_padding.is_none() && rules.size.is_empty() {
            return Vec::new();
        }
        let query = LayoutQuery { scope, sort: LayoutSort::Name, ..LayoutQuery::default() };
        let layouts = self.inspect_layout(&query).unwrap_or_default();
        let violation = |rule: String, message: String, layout: &TypeLayout| RuleViolation {
            rule,
            message,
            from: layout.path.clone().unwrap_or_else(|| layout.name.clone()),
            to: None,
            file: layout.file.clone(),
            line: layout.line,
        };
        let mut out = Vec::new();
        if let Some(limit) = rules.max_avoidable_padding {
            for layout in layouts
                .iter()
                .filter(|l| l.is_known() && l.order_fixed.is_none() && l.padding.avoidable > limit)
            {
                let Some(best) = &layout.best_order else { continue };
                let message = format!(
                    "`{}` has {} bytes of padding that another field order avoids (limit {limit}): as `{}` it takes {} bytes instead of {}",
                    layout.path.as_deref().unwrap_or(&layout.name),
                    layout.padding.avoidable,
                    best.fields.join(", "),
                    best.size,
                    layout.size,
                );
                out.push(violation(format!("max_avoidable_padding({limit})"), message, layout));
            }
        }
        for rule in &rules.size {
            let name = format!("size({} <= {})", rule.ty, rule.max);
            let mut matched: Vec<TypeLayout> = layouts
                .iter()
                .filter(|l| {
                    // a generic type is named without its parameters
                    l.name.split('<').next() == Some(rule.ty.as_str())
                        || l.path.as_deref().is_some_and(|path| glob_match(&rule.ty, path))
                })
                .cloned()
                .collect();
            let written = matched.is_empty();
            if written {
                // a type written out, or one of a dependency
                let one = LayoutQuery { ty: Some(rule.ty.clone()), ..LayoutQuery::default() };
                match self.inspect_layout(&one) {
                    Ok(found) => matched = found,
                    Err(why) => {
                        out.push(RuleViolation {
                            rule: name.clone(),
                            message: format!(
                                "`[[inspect.rules.size]]` names a type that was not found: {why}"
                            ),
                            from: rule.ty.clone(),
                            to: None,
                            file: None,
                            line: None,
                        });
                        continue;
                    }
                }
            }
            for layout in &matched {
                let path = layout.path.as_deref().unwrap_or(&layout.name);
                let shown = if written { layout.name.as_str() } else { path };
                let message = match &layout.status {
                    LayoutState::Known if layout.size <= rule.max => continue,
                    LayoutState::Known => {
                        let mut message =
                            format!("`{shown}` takes {} bytes (limit {})", layout.size, rule.max);
                        if layout.order_fixed.is_none()
                            && let Some(best) = &layout.best_order
                        {
                            message.push_str(&format!(
                                "; with its fields as `{}` it takes {}",
                                best.fields.join(", "),
                                best.size
                            ));
                        }
                        message
                    }
                    // a pattern takes in the generic types beside the others: only one
                    // that names such a type alone is told that it has no one size
                    LayoutState::DependsOn { .. } if matched.len() > 1 => continue,
                    _ => format!(
                        "`{shown}` has no one size to hold to {} bytes: {}",
                        rule.max,
                        layout.summary()
                    ),
                };
                let message = match &rule.reason {
                    Some(reason) => format!("{message}: {reason}"),
                    None => message,
                };
                out.push(violation(name.clone(), message, layout));
            }
        }
        out
    }

    /// The layout of whatever is at a byte of a file: the type a name stands for, or the
    /// type of a variable, a field or an expression.
    pub fn layout_at(&mut self, logical: &str, offset: u32) -> Option<TypeLayout> {
        let packages = self.packages();
        let env = packages.env.clone();
        let found = self.type_at(&env, logical, offset)?;
        Some(self.describe_found(&mut Describer::new(&env), found))
    }

    fn describe_found(&mut self, describer: &mut Describer<'_>, found: Found) -> TypeLayout {
        let (mut layout, id) = match found {
            Found::Definition(id) => (describer.definition(id).unwrap_or_default(), Some(id)),
            Found::Type(ty, generics) => {
                let id = match &ty {
                    Ty::Adt(id, _) => Some(*id),
                    _ => None,
                };
                (describer.describe(&ty, &generics, &[]), id)
            }
        };
        if let Some(id) = id {
            let env = describer.env;
            if let Some(scope) = env.scope_of(id.file)
                && let Some(def) = scope.adts.get(&id)
            {
                layout.path = Some(format!("{}::{}", pkg_prefix(&scope.path), def.name));
                if let Some(logical) = self.logical_of(id.file) {
                    let span = scope.def_info.get(&id).map(|info| info.name_span);
                    layout.line = span
                        .zip(self.text(&logical))
                        .map(|(span, (text, _))| LineIndex::new(&text).line_of(span.0));
                    layout.file = Some(logical);
                }
            }
        }
        layout
    }

    fn type_at(&mut self, env: &Env, logical: &str, offset: u32) -> Option<Found> {
        let info = self.ide_info(logical)?;
        let file = self.file_id(logical)?;
        let generics_at = |span: Span| generics_around(env, file, span);
        let reference = ref_at(&info.refs, offset);
        let smallest_around = |span: Span| {
            info.types
                .iter()
                .filter(|(expr, _)| expr.0 <= span.0 && span.1 <= expr.1 && span.0 < expr.1)
                .min_by_key(|(expr, _)| expr.1 - expr.0)
                .map(|(_, ty)| ty.clone())
        };
        if let Some(r) = reference {
            match &r.symbol {
                Symbol::Def(id) if env.adt(*id).is_some() => return Some(Found::Definition(*id)),
                Symbol::Def(id) => {
                    if let Some(alias) = env.alias(*id) {
                        return Some(Found::Type(alias.ty.clone(), alias.generics.clone()));
                    }
                    let ty = env
                        .const_sig(*id)
                        .map(|sig| &sig.ty)
                        .or_else(|| env.static_sig(*id).map(|sig| &sig.ty));
                    return ty.map(|ty| Found::Type(ty.clone(), Vec::new()));
                }
                Symbol::Variant(id, _) => return Some(Found::Definition(*id)),
                Symbol::Local { decl, .. } => {
                    let ty = info
                        .local_types
                        .iter()
                        .find(|(span, _)| span == decl)
                        .map(|(_, ty)| ty.clone())?;
                    return Some(Found::Type(ty, generics_at(r.span)));
                }
                Symbol::Field(adt, variant, index) => {
                    // where the field is used, the type it has there; where it is declared,
                    // the type it is declared with
                    if !r.decl
                        && let Some(ty) = smallest_around(r.span)
                    {
                        return Some(Found::Type(ty, generics_at(r.span)));
                    }
                    let def = env.adt(*adt)?;
                    let field = def.fields(*variant).get(*index as usize)?;
                    return Some(Found::Type(field.ty.clone(), def.generics.clone()));
                }
                _ => {}
            }
        }
        let span = reference.map_or((offset, offset), |r| r.span);
        smallest_around(span).map(|ty| Found::Type(ty, generics_at(span)))
    }

    /// The types a name, a path or a written type stands for. A name that several types
    /// have gives them all, the project's own first.
    fn find_type(
        &mut self,
        env: &Env,
        text: &str,
        file: Option<&str>,
    ) -> Result<Vec<Found>, String> {
        if text.is_empty() {
            return Err(
                "give a type: a name, a path such as `game::Particle`, or `Option<Box<Node>>`"
                    .to_string(),
            );
        }
        let is_path = text.chars().all(|c| c.is_alphanumeric() || c == '_' || c == ':');
        if is_path {
            let symbol_ids = build_symbol_ids(env);
            let mut exact = Vec::new();
            let mut suffix = Vec::new();
            for scope in env.scopes() {
                for (&id, def) in &scope.adts {
                    let Some((_, qualified)) = symbol_ids.get(&id) else { continue };
                    let Some(logical) = self.logical_of(id.file) else { continue };
                    if qualified == text {
                        exact.push((logical, qualified.clone(), id));
                    } else if def.name == text || qualified.ends_with(&format!("::{text}")) {
                        suffix.push((logical, qualified.clone(), id));
                    }
                }
            }
            let mut matches = if exact.is_empty() { suffix } else { exact };
            if !matches.is_empty() {
                // the project's own types before those of dependencies and of `core`
                let own: Vec<_> =
                    matches.iter().filter(|m| m.0.starts_with("src/")).cloned().collect();
                if !own.is_empty() {
                    matches = own;
                }
                matches.sort();
                return Ok(matches.into_iter().map(|(_, _, id)| Found::Definition(id)).collect());
            }
        }
        // a written type, read as the code of `file` (or of the project's first file) reads it
        let context = match file {
            Some(file) => self.normalize_logical(file),
            None => self
                .paths()
                .into_iter()
                .filter(|p| p.starts_with("src/"))
                .min_by_key(|p| (p != "src/main.ebe", p != "src/lib.ebe", p.clone()))
                .ok_or("the project has no source files")?,
        };
        let file_id =
            self.file_id(&context).ok_or_else(|| format!("source file `{context}` not found"))?;
        let scope = env.scope_of(file_id).ok_or_else(|| format!("`{context}` is in no package"))?;
        let parse = ebe_syntax::parse(&format!("type Asked = {text};"));
        let written = parse
            .errors
            .is_empty()
            .then(|| parse.syntax().descendants().find_map(ebe_syntax::ast::TypeAlias::cast))
            .flatten()
            .and_then(|alias| alias.ty())
            .ok_or_else(|| format!("`{text}` is not a type"))?;
        let type_ref = ebe_sema::item_tree::lower_type(Some(written));
        let mut problems = Vec::new();
        let ty = Resolver::for_file(env, scope, file_id).resolve_type(
            &type_ref,
            &TyCx::new(&[], None),
            &mut problems,
        );
        if let Some(problem) = problems.first() {
            return Err(format!("`{text}`: {} (read as `{context}` reads it)", problem.message));
        }
        if ty.has_error() {
            return Err(format!("no type `{text}` found"));
        }
        Ok(vec![Found::Type(ty, Vec::new())])
    }
}

/// The names of the type parameters in scope at a place in a file: those of the function
/// or type the place is in.
fn generics_around(env: &Env, file: ebe_sema::ty::FileId, span: Span) -> Vec<String> {
    let Some(scope) = env.scope_of(file) else { return Vec::new() };
    scope
        .fns
        .iter()
        .filter(|(id, _)| id.file == file)
        .filter_map(|(id, sig)| {
            let start = scope.def_info.get(id)?.name_span.0;
            (start <= span.0).then_some((start, &sig.generics))
        })
        .max_by_key(|(start, _)| *start)
        .map(|(_, generics)| generics.clone())
        .unwrap_or_default()
}

impl Engine {
    pub fn inspect_layout(
        &self,
        view: View,
        query: &LayoutQuery,
    ) -> Result<Vec<TypeLayout>, String> {
        let mut s = self.session(view);
        let out = s.inspect_layout(query);
        s.flush();
        out
    }
}
