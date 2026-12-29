//! Package scopes: every file in a directory shares one namespace.
//!
//! `build_package` resolves the item trees of a package into `PackageScope`: name tables,
//! resolved type definitions and function signatures, per-file imports, and an interface hash
//! that changes only when something observable by other code changes (never on body edits).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::consteval::{self, ConstExpr, ConstVal};
use crate::dependencies::{Interface, Read, read};
use crate::item_tree::{
    DefKind, ImplBlock, ItemTree, MetaAttr, SelfKind, TraitBoundRef, TypeRef, VariantKind,
    WherePred,
};
use crate::ty::{
    ClosureKind, DefId, Diagnostic, DynTy, FileId, FloatTy, Lit, OpaqueTy, Proj, Span, TraitRef,
    Ty, primitive_type,
};

pub const CORE: &str = "core";
/// The package that declares `TypeInfo` and what goes with it.
pub const REFLECT: &str = "core/reflect";
/// The package that declares `SchemaInfo`, `Nullable`, `Patch`, `ValidationError`, and `ApiInfo`.
pub const SCHEMA: &str = "core/schema";
/// The package that declares `ExitCode`, which `main` may return.
pub const PROCESS: &str = "core/process";
pub const TESTING: &str = "core/testing";
/// Core types visible in every file without a `use`.
pub const PRELUDE_TYPES: &[&str] = &[
    "Option",
    "Result",
    "Vec",
    "String",
    "Map",
    "Set",
    "SortedMap",
    "SortedSet",
    "Deque",
    "Heap",
    "Reverse",
    "Box",
    "Ordering",
];
/// Core traits visible in every file without a `use`: their methods can be called anywhere.
pub const PRELUDE_TRAITS: &[&str] = &[
    "Eq",
    "Ord",
    "Hash",
    "Fmt",
    "Clone",
    "Drop",
    "AsStr",
    "AsSlice",
    "AsMutSlice",
    "Add",
    "Sub",
    "Mul",
    "Div",
    "Rem",
    "Neg",
    "Index",
    "IndexMut",
    "Iterator",
    "Send",
    "Sync",
    "Plain",
    "Deref",
    "DerefMut",
    "Default",
    "One",
    "FromIterator",
];

/// The traits without methods that the compiler derives: a type has one when everything it
/// is made of does, unless it says otherwise. `Send` and `Sync` say what may cross between
/// threads, `Plain` what may be viewed as bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Marker {
    /// A value of the type can be handed to another thread.
    Send,
    /// A value of the type can be used by several threads at once through `&`.
    Sync,
    /// Every pattern of bytes of the type's size is a value of it, and none of its bytes is
    /// padding.
    Plain,
}

impl Marker {
    pub const ALL: [Marker; 3] = [Marker::Send, Marker::Sync, Marker::Plain];

    pub fn name(self) -> &'static str {
        match self {
            Marker::Send => "Send",
            Marker::Sync => "Sync",
            Marker::Plain => "Plain",
        }
    }
}

/// The traits the compiler itself turns to. An impl of one of them changes what the
/// language does with the type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum LangTrait {
    Eq,
    Ord,
    Hash,
    Fmt,
    Clone,
    Drop,
    AsStr,
    AsSlice,
    AsMutSlice,
}

impl LangTrait {
    pub const ALL: [LangTrait; 9] = [
        LangTrait::Eq,
        LangTrait::Ord,
        LangTrait::Hash,
        LangTrait::Fmt,
        LangTrait::Clone,
        LangTrait::Drop,
        LangTrait::AsStr,
        LangTrait::AsSlice,
        LangTrait::AsMutSlice,
    ];

    pub fn name(self) -> &'static str {
        match self {
            LangTrait::Eq => "Eq",
            LangTrait::Ord => "Ord",
            LangTrait::Hash => "Hash",
            LangTrait::Fmt => "Fmt",
            LangTrait::Clone => "Clone",
            LangTrait::Drop => "Drop",
            LangTrait::AsStr => "AsStr",
            LangTrait::AsSlice => "AsSlice",
            LangTrait::AsMutSlice => "AsMutSlice",
        }
    }

    /// The one method of the trait.
    pub fn method(self) -> &'static str {
        match self {
            LangTrait::Eq => "eq",
            LangTrait::Ord => "cmp",
            LangTrait::Hash => "hash",
            LangTrait::Fmt => "fmt",
            LangTrait::Clone => "clone",
            LangTrait::Drop => "drop",
            LangTrait::AsStr => "as_str",
            LangTrait::AsSlice => "as_slice",
            LangTrait::AsMutSlice => "as_mut_slice",
        }
    }

    /// Whether every type has the operation, derived from its fields unless it has an impl.
    pub fn derived(self) -> bool {
        matches!(
            self,
            LangTrait::Eq | LangTrait::Ord | LangTrait::Hash | LangTrait::Fmt | LangTrait::Clone
        )
    }
}

/// The methods a type gives the compiler in place of what it would do by itself: those of
/// its impls of the traits in `LangTrait`. The destructor is `AdtDef::drop_fn`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Hooks {
    pub eq: Option<DefId>,
    pub cmp: Option<DefId>,
    pub hash: Option<DefId>,
    pub fmt: Option<DefId>,
    pub clone: Option<DefId>,
    pub as_str: Option<DefId>,
    pub as_slice: Option<DefId>,
    /// `as_mut_slice` of `AsMutSlice`, which lends the type the methods of `[mut T]`.
    pub as_mut_slice: Option<DefId>,
}

/// OpenAPI 3.1 schema metadata attached to a `schema struct`, `schema enum`, or `schema Name = Base`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SchemaAdtMeta {
    pub is_schema: bool,
    pub is_newtype: bool,
    pub strict: bool,
    pub rename_all: Option<String>,
    pub tagging: crate::item_tree::SchemaTagging,
    pub constraints: ebe_openapi::ConstraintIr,
}

/// Resolved OpenAPI 3.1 contract (`api Name { ... }`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApiDef {
    pub id: DefId,
    pub name: String,
    pub package: String,
    pub is_pub: bool,
    pub doc: Option<String>,
    pub title: String,
    pub version: String,
    pub servers: Vec<String>,
    pub security_schemes: BTreeMap<String, ebe_openapi::SecuritySchemeIr>,
    pub routes: Vec<ApiRouteDef>,
    pub conforms_to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApiParamDef {
    pub name: String,
    pub wire_name: String,
    pub location: ebe_openapi::ParamIn,
    pub ty: Ty,
    pub required: bool,
    pub constraints: ebe_openapi::ConstraintIr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApiBodyDef {
    pub ty: Ty,
    pub required: bool,
    pub constraints: ebe_openapi::ConstraintIr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApiResponseDef {
    pub status: ebe_openapi::ResponseStatus,
    pub ty: Ty,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApiRouteDef {
    pub op_id: String,
    pub method: ebe_openapi::HttpMethod,
    pub path: String,
    pub params: Vec<ApiParamDef>,
    pub body: Option<ApiBodyDef>,
    pub responses: Vec<ApiResponseDef>,
    pub auth: Vec<String>,
    pub doc: Option<String>,
    pub deprecated: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FieldDef {
    pub name: String,
    pub ty: Ty,
    pub is_pub: bool,
    pub doc: Option<String>,
    /// Attributes kept as data for reflection; only fields of a `#[reflect]` type have any.
    pub attrs: Vec<MetaAttr>,
    /// Resolved OpenAPI/JSON Schema constraints from `where { .. }`.
    #[serde(default)]
    pub constraints: ebe_openapi::ConstraintIr,
    /// Wire JSON name (after `#[rename]` / `#[rename_all]`).
    #[serde(default)]
    pub wire_name: String,
    #[serde(default)]
    pub deprecated: Option<String>,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub write_only: bool,
    #[serde(default)]
    pub flatten: bool,
    #[serde(default)]
    pub skip: bool,
    #[serde(default)]
    pub alias: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VariantDef {
    pub name: String,
    pub kind: VariantKind,
    pub fields: Vec<FieldDef>,
    /// The number the variant casts to with `as`: the one written after `=`, or one more
    /// than the previous variant's, starting at zero.
    pub value: i128,
    pub doc: Option<String>,
    pub attrs: Vec<MetaAttr>,
    #[serde(default)]
    pub wire_name: String,
    #[serde(default)]
    pub deprecated: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AdtKind {
    Struct(Vec<FieldDef>),
    Enum(Vec<VariantDef>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AdtDef {
    pub id: DefId,
    pub name: String,
    pub generics: Vec<String>,
    pub kind: AdtKind,
    /// Declared `#[copy]`. A generic copy type is copy when all its type arguments are.
    pub copy: bool,
    /// Declared `#[reflect]`: `type_info` can describe the type.
    pub reflect: bool,
    pub is_pub: bool,
    pub drop_fn: Option<DefId>,
    pub hooks: Hooks,
    /// The type parameters marked `?Sized`, which a `dyn` type can stand in for.
    pub maybe_unsized: Vec<u32>,
    pub package: String,
    pub doc: Option<String>,
    /// Attributes kept as data for reflection; only a `#[reflect]` type has any.
    pub attrs: Vec<MetaAttr>,
    /// `#[simd]`: a struct of four lanes of one 32-bit number type, which the `simd_*`
    /// built-in functions work on all at once.
    #[serde(default)]
    pub simd: bool,
    /// The file that declares the type has `unchecked` code.
    #[serde(default)]
    pub beside_unchecked: bool,
    /// `#[keep_order]`: the fields of the struct are in the order they are in on purpose,
    /// so nothing suggests another one to save padding.
    #[serde(default)]
    pub keep_order: bool,
    /// A struct declared as `struct Id(u32);`: its fields are named by their position, and
    /// its name is a function that constructs it.
    #[serde(default)]
    pub tuple: bool,
    /// `#[must_use]`, with its reason (empty when none is given).
    #[serde(default)]
    pub must_use: Option<String>,
    /// First-class OpenAPI schema metadata when declared with `schema`.
    #[serde(default)]
    pub schema: Option<SchemaAdtMeta>,
}

impl AdtDef {
    /// True when declared with `schema Name = Base where { .. };`.
    pub fn is_schema_newtype(&self) -> bool {
        self.schema.as_ref().is_some_and(|s| s.is_newtype)
    }

    /// The wrapped base type of a `schema Name = Base` newtype.
    pub fn schema_newtype_inner(&self) -> Option<&Ty> {
        if self.is_schema_newtype() { self.struct_fields().first().map(|f| &f.ty) } else { None }
    }
    /// The type of the lanes of a `#[simd]` struct.
    pub fn simd_lane(&self) -> Option<&Ty> {
        if !self.simd {
            return None;
        }
        self.struct_fields().first().map(|f| &f.ty)
    }

    pub fn is_enum(&self) -> bool {
        matches!(self.kind, AdtKind::Enum(_))
    }
    pub fn variants(&self) -> &[VariantDef] {
        match &self.kind {
            AdtKind::Enum(v) => v,
            AdtKind::Struct(_) => &[],
        }
    }
    pub fn struct_fields(&self) -> &[FieldDef] {
        match &self.kind {
            AdtKind::Struct(f) => f,
            AdtKind::Enum(_) => &[],
        }
    }
    /// Fields of the struct (`variant == None`) or of one enum variant.
    pub fn fields(&self, variant: Option<u32>) -> &[FieldDef] {
        match (&self.kind, variant) {
            (AdtKind::Struct(f), _) => f,
            (AdtKind::Enum(v), Some(i)) => v.get(i as usize).map_or(&[], |v| &v.fields),
            (AdtKind::Enum(_), None) => &[],
        }
    }
    pub fn in_core(&self) -> bool {
        is_core_package(&self.package)
    }
    /// An enum whose variants all stand alone, like a C enum. It can be cast to an integer.
    pub fn is_plain_enum(&self) -> bool {
        matches!(&self.kind, AdtKind::Enum(vs) if vs.iter().all(|v| v.kind == VariantKind::Unit))
    }
    /// A struct without fields: its name is also its only value.
    pub fn is_unit_struct(&self) -> bool {
        matches!(&self.kind, AdtKind::Struct(fields) if fields.is_empty())
    }
    /// A struct that is one pointer to a value of its one type parameter, which may be a
    /// `dyn` type: `Box<T: ?Sized> { ptr: *T }`. One that holds a `Circle` becomes one
    /// that holds a `dyn Shape` wherever that is expected.
    pub fn is_owning_pointer(&self) -> bool {
        self.generics.len() == 1
            && self.maybe_unsized == [0]
            && matches!(self.struct_fields(), [field] if field.ty == Ty::ptr(Ty::Param(0)))
    }
    pub(crate) fn all_fields(&self) -> impl Iterator<Item = &FieldDef> {
        let (own, variants): (&[FieldDef], &[VariantDef]) = match &self.kind {
            AdtKind::Struct(f) => (f, &[]),
            AdtKind::Enum(v) => (&[], v),
        };
        own.iter().chain(variants.iter().flat_map(|v| v.fields.iter()))
    }
}

/// Name under which methods of a built-in type are registered.
pub fn prim_key(ty: &Ty) -> Option<&'static str> {
    Some(match ty {
        Ty::Str => "str",
        Ty::Char => "char",
        Ty::Bool => "bool",
        Ty::Int(i) => i.name(),
        Ty::Float(FloatTy::F32) => "f32",
        Ty::Float(FloatTy::F64) => "f64",
        _ => return None,
    })
}

/// The table of the methods `core` gives a built-in type: `prim_key` for numbers, `bool`,
/// `char` and `str`; `[]` for a view `[T]` and `[mut]` for a mutable one, `[mut T]`.
pub fn inherent_key(ty: &Ty) -> Option<&'static str> {
    match ty {
        Ty::Slice(_, false) => Some("[]"),
        Ty::Slice(_, true) => Some("[mut]"),
        other => prim_key(other),
    }
}

pub fn is_core_package(path: &str) -> bool {
    path == CORE || path.starts_with("core/")
}

/// Where the packages of a project's examples are: `examples/<name>`, and the packages under
/// a directory example (`examples/<name>/store`).
pub const EXAMPLES: &str = "examples";

/// The package an example's own paths start from, for a package of an example:
/// `examples/inventory` for `examples/inventory` and `examples/inventory/store`.
pub fn example_root(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(EXAMPLES)?.strip_prefix('/')?;
    let name = rest.split('/').next().filter(|n| !n.is_empty())?;
    Some(&path[..EXAMPLES.len() + 1 + name.len()])
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FnSig {
    pub id: DefId,
    pub name: String,
    /// Generic parameters: those of the enclosing impl first, then the function's own.
    pub generics: Vec<String>,
    /// Parameters including `self` (named "self") as the first entry for methods.
    pub params: Vec<(String, Ty)>,
    pub param_mut: Vec<bool>,
    pub ret: Ty,
    pub self_kind: Option<SelfKind>,
    pub unchecked: bool,
    #[serde(default)]
    pub is_const: bool,
    pub is_extern: bool,
    /// An extern function declared with `...`: arguments after `params` are passed as C
    /// passes the extra arguments of a variadic function.
    pub variadic: bool,
    pub link_lib: Option<String>,
    /// Linker symbol of an extern function when it differs from its name.
    pub link_name: Option<String>,
    /// The compiler's name for the operation of an extern function such as `sqrt`.
    #[serde(default)]
    pub builtin: Option<String>,
    /// The name an `#[export]` function has for C, which is its symbol.
    pub export: Option<String>,
    pub has_body: bool,
    pub is_pub: bool,
    /// The type this method belongs to.
    pub parent: Option<DefId>,
    /// The built-in type this method belongs to (`impl str` in `core`).
    pub prim_self: Option<Ty>,
    /// Marked `#[test]`, with what the attribute says.
    pub test: Option<crate::item_tree::TestAttr>,
    /// Marked `#[track_caller]`: calls pass the place they are written at as a hidden last
    /// argument.
    pub track_caller: bool,
    /// `#[must_use]`, with its reason (empty when none is given): leaving the result of a
    /// call unused is warned about.
    #[serde(default)]
    pub must_use: Option<String>,
    /// `#[inline]` or `#[inline(never)]`.
    #[serde(default)]
    pub inline: Option<crate::item_tree::Inline>,
    /// `#[cold]`: the function is seldom called.
    #[serde(default)]
    pub cold: bool,
    /// `#[optimize(..)]`.
    #[serde(default)]
    pub optimize: Option<crate::item_tree::Optimize>,
    /// `#[points_into_self]`: where the result points, for the check of dangling references.
    #[serde(default)]
    pub points_into_self: bool,
    /// `#[frees_argument]`, `#[empties_self]` or `#[reserves_room]`.
    #[serde(default)]
    pub memory: Option<crate::item_tree::Memory>,
    pub package: String,
    /// How many of `generics` belong to what the function is written in: the type parameters
    /// of the impl, or `Self` and the type parameters of the trait.
    pub impl_arity: u32,
    /// What `Self` is for a method, in terms of `generics`.
    pub self_ty: Option<Ty>,
    /// The trait that declares this method.
    pub trait_decl: Option<DefId>,
    /// The impl of a trait this method is part of.
    pub trait_impl: Option<ImplId>,
    /// What the function asks of its type parameters: the bounds of the impl it is written
    /// in first, then its own from `own_bounds` on.
    pub bounds: Vec<Bound>,
    pub own_bounds: u32,
    /// An associated type that has to be looked up appears in the parameters, the result
    /// or the bounds: using the function means working those out for its type arguments.
    pub has_proj: bool,
    /// The type parameters marked `?Sized`, which a `dyn` type can stand in for.
    pub maybe_unsized: Vec<u32>,
    /// The `impl Trait` types of the result, by their index.
    #[serde(default)]
    pub opaques: Vec<Opaque>,
}

/// One `impl Trait` of a function's result.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Opaque {
    /// What the type implements: the type of each bound is the opaque type itself.
    pub bounds: Vec<Bound>,
    /// The type the body returns. A package is built without it; it is filled in once the
    /// bodies have been checked, so that it is part of the interface callers depend on.
    pub hidden: Hidden,
}

/// The type behind an `impl Trait`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Hidden {
    /// Not worked out, or the body does not settle it.
    #[default]
    Unknown,
    /// In terms of the function's type parameters, with no `impl Trait` left in it.
    Known(Ty),
    /// It would contain itself: what to report.
    Cycle(String),
}

/// `T: Shape`: a type has to implement a trait.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Bound {
    pub ty: Ty,
    pub trait_ref: TraitRef,
    /// `Iterator<Item = i32>`: what associated types of the trait have to be, by index.
    pub assoc_eq: Vec<(u32, Ty)>,
}

impl Bound {
    pub fn subst(&self, args: &[Ty]) -> Bound {
        Bound {
            ty: self.ty.subst(args),
            trait_ref: self.trait_ref.subst(args),
            assoc_eq: self.assoc_eq.iter().map(|(i, t)| (*i, t.subst(args))).collect(),
        }
    }

    /// Whether this is the bound of `ty` by the trait, whatever it says of associated types.
    pub fn is(&self, ty: &Ty, tr: &TraitRef) -> bool {
        self.ty == *ty && self.trait_ref == *tr
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TraitDef {
    pub id: DefId,
    pub name: String,
    pub package: String,
    pub is_pub: bool,
    /// `Self` first, then the trait's own type parameters.
    pub generics: Vec<String>,
    /// `trait Ord: Eq`: what a type must implement as well, in terms of `generics`.
    pub supertraits: Vec<TraitRef>,
    /// `type Item;`: types each impl names.
    pub assoc_types: Vec<String>,
    /// `type Target: ?Sized;`: the associated types, by index, that may be a `dyn` type.
    pub assoc_unsized: Vec<u32>,
    pub methods: BTreeMap<String, DefId>,
    /// The methods in the order they are declared.
    pub method_order: Vec<DefId>,
    /// `const SIDES: i32;`, in the order declared.
    pub consts: Vec<TraitConst>,
    pub doc: Option<String>,
}

/// A constant a trait declares.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TraitConst {
    pub id: DefId,
    pub name: String,
    /// In terms of the trait's `generics`.
    pub ty: Ty,
    /// Whether an impl may leave it out.
    pub has_default: bool,
    /// The default, when it is a constant expression, which an impl in another package
    /// works out for itself.
    pub default: Option<crate::consteval::ConstExpr>,
}

/// An impl of a trait: the `index`-th impl block of `file`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ImplId {
    pub file: FileId,
    pub index: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImplDef {
    pub id: ImplId,
    pub package: String,
    /// The dependency the impl is written in; empty for the project itself.
    pub owner: String,
    pub generics: Vec<String>,
    /// What the impl asks of its type parameters: `impl<T: Shape> Shape for Vec<T>`.
    pub bounds: Vec<Bound>,
    pub trait_ref: TraitRef,
    /// The type the trait is implemented for, in terms of `generics`.
    pub self_ty: Ty,
    /// What the associated types of the trait are, in the order the trait declares them.
    pub assoc_types: Vec<Ty>,
    pub methods: BTreeMap<String, DefId>,
    /// The constants the impl has, by name: those it writes and, without type parameters,
    /// those it takes from the trait's defaults.
    pub consts: BTreeMap<String, DefId>,
    /// `impl !Sync for Cell<T>`: the type does not implement the trait.
    pub negative: bool,
}

/// What kind of type an impl is for. Two impls of one trait can only be for the same type
/// when their types have the same head.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum HeadKey {
    Adt(DefId),
    /// A built-in type, by name: `i32`, `str`.
    Prim(String),
    Slice,
}

pub fn head_key(ty: &Ty) -> Option<HeadKey> {
    match ty {
        Ty::Adt(id, _) => Some(HeadKey::Adt(*id)),
        Ty::Slice(..) => Some(HeadKey::Slice),
        other => prim_key(other).map(|key| HeadKey::Prim(key.to_string())),
    }
}

/// Match a type against the type an impl is for, in which each `Ty::Param` stands for
/// whatever it is first matched with. `out` has one slot per parameter.
pub fn match_ty(pattern: &Ty, ty: &Ty, out: &mut [Option<Ty>]) -> bool {
    match (pattern, ty) {
        (Ty::Param(i), _) => match out.get_mut(*i as usize) {
            Some(Some(bound)) => bound == ty,
            Some(slot) => {
                *slot = Some(ty.clone());
                true
            }
            None => false,
        },
        (Ty::Adt(a, xs), Ty::Adt(b, ys)) => {
            a == b && xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| match_ty(x, y, out))
        }
        (Ty::Ref(x, m), Ty::Ref(y, n)) => m == n && match_ty(x, y, out),
        (Ty::Ptr(x), Ty::Ptr(y)) => match_ty(x, y, out),
        (Ty::Slice(x, m), Ty::Slice(y, n)) => m == n && match_ty(x, y, out),
        (Ty::Array(x, n), Ty::Array(y, m)) => n == m && match_ty(x, y, out),
        (Ty::FnPtr(xs, xr), Ty::FnPtr(ys, yr)) => {
            xs.len() == ys.len()
                && xs.iter().zip(ys).all(|(x, y)| match_ty(x, y, out))
                && match_ty(xr, yr, out)
        }
        (Ty::Proj(x), Ty::Proj(y)) => {
            x.assoc == y.assoc
                && x.trait_ref.trait_id == y.trait_ref.trait_id
                && x.trait_ref.args.len() == y.trait_ref.args.len()
                && match_ty(&x.self_ty, &y.self_ty, out)
                && x.trait_ref.args.iter().zip(&y.trait_ref.args).all(|(a, b)| match_ty(a, b, out))
        }
        (Ty::Dyn(x), Ty::Dyn(y)) => {
            x.trait_ref.trait_id == y.trait_ref.trait_id
                && x.trait_ref.args.len() == y.trait_ref.args.len()
                && x.assoc.len() == y.assoc.len()
                && x.trait_ref.args.iter().zip(&y.trait_ref.args).all(|(a, b)| match_ty(a, b, out))
                && x.assoc.iter().zip(&y.assoc).all(|(a, b)| match_ty(a, b, out))
        }
        _ => pattern == ty,
    }
}

impl FnSig {
    pub fn fn_ptr_ty(&self) -> Ty {
        Ty::FnPtr(self.params.iter().map(|p| p.1.clone()).collect(), Box::new(self.ret.clone()))
    }
}

/// `static NAME: Type = value;`: a value that lives as long as the program, made the
/// first time it is used.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StaticSig {
    pub id: DefId,
    pub name: String,
    pub ty: Ty,
    pub is_pub: bool,
    /// `#[thread_local]`: every thread has a value of its own.
    pub thread_local: bool,
    /// Where the type is written.
    pub ty_span: Span,
    /// The function that makes the value the static starts as: `fn() -> Type`, with the
    /// value as its body. It is checked and compiled like any function of the file.
    pub init: FnSig,
    /// True when the static is promoted directly to read-only static data with no runtime
    /// lazy-initialization check.
    #[serde(default)]
    pub const_promoted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ConstSig {
    pub id: DefId,
    pub name: String,
    pub ty: Ty,
    /// The value of a constant of a number, `bool`, `char` or `str` type. `None` where it is
    /// not known: it takes running code that has not run, or the constant is in error.
    pub value: Option<Lit>,
    pub is_pub: bool,
    /// The value of a constant of a struct, enum, tuple or array type; `value` is then unused.
    #[serde(default)]
    pub aggregate: Option<crate::consteval::ConstVal>,
    /// True when the constant's initializer is evaluated by the MIR constant interpreter
    /// (e.g. calls a `const fn` or uses a block/loop).
    #[serde(default)]
    pub eval_in_mir: bool,
    /// Synthetic zero-argument `const fn` signature for checking/lowering an `eval_in_mir` constant.
    #[serde(default)]
    pub init: Option<Box<FnSig>>,
    /// Generic parameters inherited from an enclosing `impl<T>` block.
    #[serde(default)]
    pub generics: Vec<String>,
    /// The trait, when this is a constant of a trait or of an impl of one.
    pub of_trait: Option<DefId>,
}

/// The constants impls of traits give types, by the name of each: the trait and the
/// constant of every one.
pub type AssocTraitConsts = BTreeMap<HeadKey, BTreeMap<String, Vec<(DefId, DefId)>>>;

/// The constants that are named through a type: `Vec3::ZERO`.
#[derive(Debug, Clone, Default)]
pub struct AssocConsts {
    /// Those of the inherent impls of the package.
    pub inherent: BTreeMap<DefId, BTreeMap<String, DefId>>,
    /// Those of its impls of traits.
    pub traits: AssocTraitConsts,
}

/// `type Name<T> = Type;`: what the alias stands for, with its own type parameters as
/// `Ty::Param`s, which a use of it replaces by the arguments it gives.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AliasSig {
    pub id: DefId,
    pub name: String,
    pub generics: Vec<String>,
    pub ty: Ty,
    pub is_pub: bool,
}

/// What a `use` declaration brought into a file. A name may denote a package, or a type
/// and/or value from another package.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Import {
    pub package: Option<String>,
    pub ty: Option<DefId>,
    pub value: Option<DefId>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefInfo {
    pub name_span: Span,
    pub doc: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageScope {
    pub path: String,
    /// The names that a `use` that failed would have brought into its file, and where that
    /// `use` is: what is said of them follows from it.
    pub failed_imports: Vec<(FileId, String, Span)>,
    pub files: Vec<FileId>,
    pub types: BTreeMap<String, DefId>,
    pub values: BTreeMap<String, DefId>,
    pub adts: BTreeMap<DefId, AdtDef>,
    pub fns: BTreeMap<DefId, FnSig>,
    pub consts: BTreeMap<DefId, ConstSig>,
    pub statics: BTreeMap<DefId, StaticSig>,
    /// The type aliases of the package.
    pub aliases: BTreeMap<DefId, AliasSig>,
    /// First-class `api` contract definitions in this package.
    #[serde(default)]
    pub apis: BTreeMap<DefId, ApiDef>,
    pub methods: BTreeMap<DefId, BTreeMap<String, DefId>>,
    /// Methods `core` defines on built-in types, by type name (`str`, `char`, `i32`, ...).
    pub prim_methods: BTreeMap<String, BTreeMap<String, DefId>>,
    pub imports: BTreeMap<FileId, BTreeMap<String, Import>>,
    /// The dependency this package belongs to; empty for the project's own packages.
    pub owner: String,
    pub traits: BTreeMap<DefId, TraitDef>,
    pub impls: BTreeMap<ImplId, ImplDef>,
    /// Where each impl of a trait starts and its type ends, for messages about it.
    pub impl_spans: BTreeMap<ImplId, Span>,
    pub def_info: BTreeMap<DefId, DefInfo>,
    /// The `#[deprecated]` definitions, with their notes (empty when none is given).
    #[serde(default)]
    pub deprecated: BTreeMap<DefId, String>,
    /// The index of each definition's `DefId`, by its position in its file's item tree.
    pub def_keys: BTreeMap<FileId, Vec<u32>>,
    /// The files that hold tests only (`*_test.ebe`): nothing in them is part of a program.
    pub test_files: BTreeSet<FileId>,
    /// The features of the package's manifest, and which of them the build turned on: what
    /// `#[cfg(feature = "..")]` in its files sees.
    pub features: crate::cfg::Features,
    pub diagnostics: Vec<(FileId, Diagnostic)>,
    /// The constants whose value was asked for while it was not known. The engine works
    /// them out and builds the package again with [PackageInput::known].
    #[serde(default)]
    pub wanted: Vec<DefId>,
    /// Hash of everything other code can observe. Body edits never change it.
    pub interface_hash: [u8; 32],
    /// Hash of file metadata (package path, imports, and definition spans/docs).
    pub meta_hash: [u8; 32],
    /// Hash of traits and trait impls declared in this package.
    pub impls_hash: [u8; 32],
}

mod build;
mod consts;
mod display;
mod env;
mod extern_abi;
mod resolve;
mod trait_consts;

pub use build::{ConstFailure, KnownConst, PackageInput, build_package, package_deps};
pub use env::{CoreItems, Env};
pub use extern_abi::{c_shaped, clone_blocker_reason, hash_blocker_reason, reflect_blocker_reason};
pub use resolve::{HOLE, MAX_TUPLE, Res, Resolver, TyCx};
