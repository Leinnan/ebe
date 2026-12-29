//! Size, alignment and field offsets of concrete types.
//!
//! Structs use C layout (fields in declaration order). Enums are a `u32` tag followed by the
//! fields of the active variant, each variant laid out like a struct that starts with the tag.
//!
//! [`Layouts`] is what the code generators use, so what it says is what a program gets. It
//! trusts its input: the type must be concrete and must not contain itself by value. Tools
//! that look at code as it is being written ask [`layout_status`] first.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::scope::{AdtKind, Env, FieldDef, PackageScope};
use crate::ty::{Code, DefId, DiagData, Diagnostic, FileId, FloatTy, IntTy, Ty};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub size: u64,
    pub align: u64,
}

#[derive(Debug, Clone)]
pub struct AdtLayout {
    pub layout: Layout,
    /// Field offsets: one list for a struct, one list per variant for an enum.
    pub offsets: Vec<Vec<u64>>,
}

pub const TAG_SIZE: u64 = 4;
/// Bytes in a pointer on the target.
pub fn ptr_size() -> u64 {
    crate::target::pointer_bytes()
}

pub fn align_up(value: u64, align: u64) -> u64 {
    value.div_ceil(align) * align
}

/// Whether a value of `ty` would hold something of a type that is in error, such as an array
/// whose length is not known. The layout of such a type says nothing.
pub fn has_error(
    env: &Env,
    own_adts: &std::collections::BTreeMap<DefId, crate::scope::AdtDef>,
    ty: &Ty,
) -> bool {
    fn walk(
        env: &Env,
        own: &std::collections::BTreeMap<DefId, crate::scope::AdtDef>,
        ty: &Ty,
        seen: &mut Vec<Ty>,
    ) -> bool {
        match ty {
            Ty::Error => true,
            Ty::Array(elem, _) => walk(env, own, elem, seen),
            Ty::Adt(id, args) => {
                if seen.contains(ty) {
                    return false;
                }
                seen.push(ty.clone());
                let Some(def) = own.get(id).or_else(|| env.adt(*id)) else { return false };
                let mut fields: Box<dyn Iterator<Item = &crate::scope::FieldDef>> = match &def.kind
                {
                    crate::scope::AdtKind::Struct(fields) => Box::new(fields.iter()),
                    crate::scope::AdtKind::Enum(variants) => {
                        Box::new(variants.iter().flat_map(|v| &v.fields))
                    }
                };
                fields.any(|f| walk(env, own, &f.ty.subst(args), seen))
            }
            _ => false,
        }
    }
    walk(env, own_adts, ty, &mut Vec::new())
}

pub struct Layouts<'a> {
    env: &'a Env,
    own_adts: Option<&'a std::collections::BTreeMap<DefId, crate::scope::AdtDef>>,
    /// Bytes in a pointer, and in an `isize` or `usize`.
    ptr: u64,
    cache: HashMap<Ty, Layout>,
    adts: HashMap<Ty, AdtLayout>,
}

impl<'a> Layouts<'a> {
    /// Layouts on the target this process builds for.
    pub fn new(env: &'a Env) -> Self {
        Self::with_pointer_bytes(env, ptr_size())
    }

    /// Layouts that also see ADTs of the package currently being built.
    pub fn with_own_adts(
        env: &'a Env,
        own_adts: &'a std::collections::BTreeMap<DefId, crate::scope::AdtDef>,
    ) -> Self {
        Layouts {
            env,
            own_adts: Some(own_adts),
            ptr: ptr_size(),
            cache: HashMap::new(),
            adts: HashMap::new(),
        }
    }

    /// Layouts where a pointer has this many bytes, whatever the target is: what a tool
    /// uses to say how large a type is on a machine with pointers of another size.
    pub fn with_pointer_bytes(env: &'a Env, ptr: u64) -> Self {
        Layouts { env, own_adts: None, ptr, cache: HashMap::new(), adts: HashMap::new() }
    }

    pub fn env(&self) -> &'a Env {
        self.env
    }

    pub fn pointer_bytes(&self) -> u64 {
        self.ptr
    }

    pub fn of(&mut self, ty: &Ty) -> Layout {
        // Fast-path every O(1) type without hashing or allocating a HashMap key.
        match ty {
            Ty::Int(IntTy::Isize | IntTy::Usize) => {
                return Layout { size: self.ptr, align: self.ptr };
            }
            Ty::Int(i) => {
                let bytes = (i.bits() / 8) as u64;
                return Layout { size: bytes, align: bytes };
            }
            Ty::Float(FloatTy::F32) | Ty::Char => return Layout { size: 4, align: 4 },
            Ty::Float(FloatTy::F64) => return Layout { size: 8, align: 8 },
            Ty::Bool => return Layout { size: 1, align: 1 },
            Ty::Ref(inner, _) | Ty::Ptr(inner) => {
                let p = self.ptr;
                return if matches!(**inner, Ty::Dyn(_)) {
                    Layout { size: 2 * p, align: p }
                } else {
                    Layout { size: p, align: p }
                };
            }
            Ty::FnPtr(..) => {
                let p = self.ptr;
                return Layout { size: p, align: p };
            }
            Ty::Str | Ty::Slice(..) => {
                let p = self.ptr;
                return Layout { size: 2 * p, align: p };
            }
            Ty::Unit
            | Ty::Never
            | Ty::Error
            | Ty::Param(_)
            | Ty::Infer(_)
            | Ty::Proj(_)
            | Ty::Dyn(_) => {
                return Layout { size: 0, align: 1 };
            }
            Ty::Opaque(_) => {
                let env = self.env;
                return match &*env.reveal(ty) {
                    Ty::Opaque(_) => Layout { size: 0, align: 1 },
                    hidden => self.of(hidden),
                };
            }
            Ty::Array(..) | Ty::Adt(..) => {}
        }
        if let Some(l) = self.cache.get(ty) {
            return *l;
        }
        let layout = match ty {
            Ty::Array(elem, n) => {
                let e = self.of(elem);
                Layout { size: e.size * n, align: e.align.max(1) }
            }
            Ty::Adt(..) => self.adt(ty).layout,
            _ => unreachable!(),
        };
        self.cache.insert(ty.clone(), layout);
        layout
    }

    pub fn adt(&mut self, ty: &Ty) -> &AdtLayout {
        static EMPTY: std::sync::OnceLock<AdtLayout> = std::sync::OnceLock::new();
        let empty = || {
            EMPTY.get_or_init(|| AdtLayout {
                layout: Layout { size: 0, align: 1 },
                offsets: vec![Vec::new()],
            })
        };
        if self.adts.contains_key(ty) {
            return &self.adts[ty];
        }
        let Ty::Adt(id, targs) = ty else {
            return empty();
        };
        let env = self.env;
        let Some(def) = self.own_adts.and_then(|m| m.get(id)).or_else(|| env.adt(*id)) else {
            return empty();
        };
        let place_fields = |this: &mut Self, start: u64, fields: &[FieldDef]| {
            let mut offset = start;
            let mut align = 1;
            let mut offsets = Vec::with_capacity(fields.len());
            for f in fields {
                let l = this.of(&f.ty.subst(targs));
                offset = align_up(offset, l.align);
                offsets.push(offset);
                offset += l.size;
                align = align.max(l.align);
            }
            (offsets, offset, align)
        };
        let result = match &def.kind {
            AdtKind::Struct(fields) => {
                let (offsets, end, align) = place_fields(self, 0, fields);
                // a `#[simd]` struct is kept where a vector register loads it in one step
                let align = if def.simd { align.max(16) } else { align };
                AdtLayout {
                    layout: Layout { size: align_up(end, align), align },
                    offsets: vec![offsets],
                }
            }
            AdtKind::Enum(variants) if variants.is_empty() => {
                AdtLayout { layout: Layout { size: 0, align: 1 }, offsets: Vec::new() }
            }
            AdtKind::Enum(variants) => {
                let mut size = TAG_SIZE;
                let mut align = TAG_SIZE;
                let mut all = Vec::with_capacity(variants.len());
                for v in variants {
                    let (offsets, end, a) = place_fields(self, TAG_SIZE, &v.fields);
                    size = size.max(end);
                    align = align.max(a);
                    all.push(offsets);
                }
                AdtLayout { layout: Layout { size: align_up(size, align), align }, offsets: all }
            }
        };
        self.adts.entry(ty.clone()).or_insert(result)
    }

    /// Offset of a field of a struct (`variant == None`) or enum variant.
    pub fn field_offset(&mut self, ty: &Ty, variant: Option<u32>, index: u32) -> u64 {
        let adt = self.adt(ty);
        adt.offsets
            .get(variant.unwrap_or(0) as usize)
            .and_then(|o| o.get(index as usize))
            .copied()
            .unwrap_or(0)
    }
}

/// Whether [`Layouts`] can be asked about a type, and whether its answer means anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutStatus {
    /// Every part of the type has a size.
    Known,
    /// The size follows from what these type parameters (by index) stand for.
    DependsOn(Vec<u32>),
    /// The type has no size to give. `Layouts` must not be asked.
    Unknown(NoLayout),
}

/// Why a type has no layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoLayout {
    /// It contains itself by value, so it would have no end.
    Recursive,
    /// Part of it is in error, not yet inferred, or a type that is not declared.
    Unresolved,
    /// A `dyn` type by value: its size is that of whatever is behind it.
    Unsized,
}

impl NoLayout {
    pub fn reason(self) -> &'static str {
        match self {
            NoLayout::Recursive => "the type contains itself by value",
            NoLayout::Unresolved => "part of the type is not known",
            NoLayout::Unsized => "a `dyn` type has the size of what is behind it",
        }
    }
}

/// What can be said about the layout of `ty`. `unsized_params` are the type parameters in
/// scope that a `dyn` type may stand in for: a pointer to one of them is one or two words.
pub fn layout_status(env: &Env, ty: &Ty, unsized_params: &[u32]) -> LayoutStatus {
    let mut walk = StatusWalk {
        env,
        unsized_params,
        visiting: Vec::new(),
        known: HashSet::new(),
        params: BTreeSet::new(),
        why: NoLayout::Unresolved,
    };
    if !walk.sized(ty) {
        LayoutStatus::Unknown(walk.why)
    } else if walk.params.is_empty() {
        LayoutStatus::Known
    } else {
        LayoutStatus::DependsOn(walk.params.into_iter().collect())
    }
}

/// A type as its declaration names it, `Pair<A, B>` with its own parameters as arguments,
/// and what can be said about its layout. `Vec<T>` is `Known`: it holds only a pointer to
/// its elements.
pub fn definition_status(env: &Env, id: DefId) -> Option<(Ty, LayoutStatus)> {
    let def = env.adt(id)?;
    let ty = Ty::Adt(id, (0..def.generics.len() as u32).map(Ty::Param).collect());
    let status = layout_status(env, &ty, &def.maybe_unsized);
    Some((ty, status))
}

struct StatusWalk<'a> {
    env: &'a Env,
    unsized_params: &'a [u32],
    /// The types the walk is inside of, by value.
    visiting: Vec<Ty>,
    /// Types found to have a size that depends on no parameter.
    known: HashSet<Ty>,
    params: BTreeSet<u32>,
    /// Why the walk failed, when it did.
    why: NoLayout,
}

impl StatusWalk<'_> {
    fn note_params(&mut self, ty: &Ty) {
        ty.walk(&mut |t| {
            if let Ty::Param(i) = t {
                self.params.insert(*i);
            }
        });
    }

    /// False when the type has no size. Parameters the size depends on go to `params`.
    fn sized(&mut self, ty: &Ty) -> bool {
        match ty {
            // whatever the body returns by value has a size
            Ty::Opaque(_) => true,
            Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str | Ty::Unit | Ty::Never => {
                true
            }
            Ty::Slice(..) | Ty::FnPtr(..) => true,
            Ty::Ref(inner, _) | Ty::Ptr(inner) => match &**inner {
                Ty::Param(i) => {
                    if self.unsized_params.contains(i) {
                        self.params.insert(*i);
                    }
                    true
                }
                // an associated type may be a `dyn` type only through a parameter
                Ty::Proj(_) => {
                    let proj = crate::traits::normalize(self.env, &[], None, inner);
                    match proj {
                        Ty::Proj(_) if proj.has_param() => {
                            self.note_params(&proj);
                            true
                        }
                        Ty::Proj(_) | Ty::Error | Ty::Infer(_) => false,
                        _ => true,
                    }
                }
                Ty::Error | Ty::Infer(_) => false,
                _ => true,
            },
            Ty::Param(i) => {
                self.params.insert(*i);
                true
            }
            Ty::Proj(_) => {
                let proj = crate::traits::normalize(self.env, &[], None, ty);
                match proj {
                    Ty::Proj(_) if proj.has_param() => {
                        self.note_params(&proj);
                        true
                    }
                    Ty::Proj(_) => false,
                    other => self.sized(&other),
                }
            }
            Ty::Dyn(_) => {
                self.why = NoLayout::Unsized;
                false
            }
            Ty::Error | Ty::Infer(_) => false,
            Ty::Array(elem, _) => self.sized(elem),
            Ty::Adt(id, targs) => {
                if self.known.contains(ty) {
                    return true;
                }
                if self.visiting.contains(ty) {
                    self.why = NoLayout::Recursive;
                    return false;
                }
                let env = self.env;
                let Some(def) = env.adt(*id) else { return false };
                let before = self.params.len();
                self.visiting.push(ty.clone());
                let ok = def.all_fields().all(|f| self.sized(&f.ty.subst(targs)));
                self.visiting.pop();
                if ok && self.params.len() == before && !ty.has_param() {
                    self.known.insert(ty.clone());
                }
                ok
            }
        }
    }
}

/// The order of a struct's fields that leaves no holes between them, as indexes into the
/// declared order, and the size the struct then has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BestOrder {
    pub order: Vec<u32>,
    pub size: u64,
}

/// The most strictly aligned field first. Fields of one alignment keep the order they have,
/// so as few as possible move. Every size is a multiple of its alignment, so each field
/// starts where the one before ends, and only the end of the struct can still need padding:
/// no order is smaller.
pub fn best_order(fields: &[Layout], align: u64) -> BestOrder {
    let mut order: Vec<u32> = (0..fields.len() as u32).collect();
    order.sort_by_key(|i| std::cmp::Reverse(fields[*i as usize].align));
    let used: u64 = fields.iter().map(|f| f.size).sum();
    BestOrder { order, size: align_up(used, align.max(1)) }
}

/// The structs that the C functions of a package take or give, by value or through a
/// pointer, and the structs inside those: C code has a declaration of its own for each,
/// with the fields in the same order.
pub fn shared_with_c(env: &Env, scope: &PackageScope) -> BTreeSet<DefId> {
    fn reach(env: &Env, ty: &Ty, out: &mut BTreeSet<DefId>) {
        match ty {
            Ty::Adt(id, targs) => {
                if !out.insert(*id) {
                    return;
                }
                let Some(def) = env.adt(*id) else { return };
                for field in def.all_fields() {
                    reach(env, &field.ty.subst(targs), out);
                }
            }
            Ty::Ref(inner, _) | Ty::Ptr(inner) | Ty::Array(inner, _) | Ty::Slice(inner, _) => {
                reach(env, inner, out)
            }
            Ty::FnPtr(params, ret) => {
                params.iter().for_each(|p| reach(env, p, out));
                reach(env, ret, out);
            }
            _ => {}
        }
    }
    let mut out = BTreeSet::new();
    for sig in scope.fns.values().filter(|sig| sig.is_extern || sig.export.is_some()) {
        sig.params.iter().for_each(|(_, ty)| reach(env, ty, &mut out));
        reach(env, &sig.ret, &mut out);
    }
    out
}

/// A struct is warned about when another order of its fields saves this share of its size,
/// in percent. A share and not a number of bytes: 8 bytes of a 24-byte struct that a program
/// keeps thousands of are worth a change, 8 bytes of the one 1000-byte struct that holds its
/// state are not. The tools show every byte either way.
pub const AVOIDABLE_PERCENT: u64 = 10;
/// An enum is warned about when its largest variant needs this many bytes more than the
/// next largest.
pub const VARIANT_GAP: u64 = 200;

/// Whether saving `saved` bytes of a struct of `size` bytes is worth a warning.
pub fn worth_reordering(saved: u64, size: u64) -> bool {
    saved > 0 && saved * 100 >= size * AVOIDABLE_PERCENT
}

/// Warnings about the layouts of the types a file declares: a struct that would be smaller
/// with its fields in another order, an enum one variant of which makes all of them large.
///
/// Nothing is said of a struct whose order is not free: one marked `#[keep_order]`, a
/// `#[reflect]` or `#[simd]` one, one whose layout follows from a type parameter, and one
/// that functions of C in its package take or give.
pub fn layout_warnings(env: &Env, file: FileId) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut layouts = Layouts::new(env);
    let mut shared: Option<BTreeSet<DefId>> = None;
    for (id, info) in env.file_definitions(file) {
        let Some(def) = env.adt(*id) else { continue };
        let fixed = def.keep_order || def.reflect || def.simd;
        let worth_a_look = match &def.kind {
            AdtKind::Struct(fields) => !fixed && fields.len() > 1,
            // a `#[copy]` enum cannot put anything in a `Box`
            AdtKind::Enum(variants) => !def.copy && variants.len() > 1,
        };
        if !worth_a_look {
            continue;
        }
        let Some((ty, LayoutStatus::Known)) = definition_status(env, *id) else { continue };
        let adt = layouts.adt(&ty).clone();
        match &def.kind {
            AdtKind::Struct(fields) => {
                let places: Vec<Layout> = fields.iter().map(|f| layouts.of(&f.ty)).collect();
                let best = best_order(&places, adt.layout.align);
                let size = adt.layout.size;
                let saved = size - best.size;
                if !worth_reordering(saved, size) {
                    continue;
                }
                let shared = shared.get_or_insert_with(|| {
                    env.scope_of(file).map(|scope| shared_with_c(env, scope)).unwrap_or_default()
                });
                if shared.contains(id) {
                    continue;
                }
                let names: Vec<String> =
                    best.order.iter().map(|i| fields[*i as usize].name.clone()).collect();
                let message = format!(
                    "struct `{}` takes {size} bytes, {saved} of them padding that another field order avoids: \
                     as `{}` it takes {}; mark it `#[keep_order]` if the order matters",
                    def.name,
                    names.join(", "),
                    best.size,
                );
                out.push(
                    Diagnostic::warning(Code::AvoidablePadding, info.name_span, message).with_data(
                        DiagData {
                            name: Some(def.name.clone()),
                            items: names,
                            ..Default::default()
                        },
                    ),
                );
            }
            AdtKind::Enum(variants) => {
                // where each variant ends: its tag, then its fields
                let mut ends: Vec<(u64, &str)> = variants
                    .iter()
                    .zip(&adt.offsets)
                    .map(|(variant, offsets)| {
                        let end = match (variant.fields.last(), offsets.last()) {
                            (Some(field), Some(offset)) => offset + layouts.of(&field.ty).size,
                            _ => TAG_SIZE,
                        };
                        (end, variant.name.as_str())
                    })
                    .collect();
                ends.sort_by_key(|(end, _)| std::cmp::Reverse(*end));
                let [(largest, name), (next, _), ..] = ends.as_slice() else { continue };
                if largest - next < VARIANT_GAP {
                    continue;
                }
                let message = format!(
                    "variant `{name}` of enum `{}` needs {largest} bytes and the next largest {next}, \
                     so every `{}` takes {} bytes; put its large fields in a `Box`",
                    def.name, def.name, adt.layout.size,
                );
                out.push(
                    Diagnostic::warning(Code::LargeEnumVariant, info.name_span, message)
                        .with_data(DiagData { name: Some(name.to_string()), ..Default::default() }),
                );
            }
        }
    }
    out
}
