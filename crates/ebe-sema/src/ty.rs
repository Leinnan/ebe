//! Core identifiers, resolved types and diagnostics shared by every later stage.

use serde::{Deserialize, Serialize};

/// Stable identifier of a source file: made from its logical path (`core/vec.ebe`), so it
/// stays valid across daemon restarts and is the same in every project that has the file
/// there, which is what lets projects share what was made from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FileId(pub u32);

/// A definition: the `index`-th entry of the item tree of `file`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DefId {
    pub file: FileId,
    pub index: u32,
}

/// Byte range in a source file.
pub type Span = (u32, u32);

/// The message of an error about a name reached through an import that an import cycle cut
/// off. The cycle itself is reported once at each `use` on it; these errors would only repeat
/// it, so they are dropped before anyone sees them.
pub const CUT_BY_CYCLE: &str = "\u{1}reached through an import cut off by a cycle";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Severity {
    Error,
    Warning,
}

/// What kind of problem a diagnostic is, for tools: an editor's quick fixes, filters in
/// scripts. Every warning has one, since `[lints]` and `#[allow]` name warnings by it; most
/// errors have none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Code {
    /// No item, variable or field of that name is in scope.
    UnknownName,
    /// A variable that is changed but not declared `mut`.
    NotMut,
    /// A variable declared `mut` that is never changed.
    UnneededMut,
    UnusedVariable,
    UnusedImport,
    /// A `match` that does not cover every value.
    NonExhaustive,
    /// Code, or a pattern, that can never run.
    Unreachable,
    MismatchedTypes,
    /// No method of that name for the type.
    NoMethod,
    /// An item that is not public where it is used.
    Private,
    /// A use of a `#[deprecated]` definition.
    Deprecated,
    /// A struct with padding that another order of its fields would not have.
    AvoidablePadding,
    /// An enum one variant of which makes every value much larger than the others need.
    LargeEnumVariant,
    /// A `#[must_use]` value that a statement drops.
    UnusedResult,
    /// A link in a doc comment that names nothing documented; `ebe doc` reports it.
    BrokenDocLink,
    /// A file or region that a doc comment shows code from and that is not there; `ebe doc`
    /// reports it.
    MissingDocExample,
    /// A use of a reference after the value it points into was moved or dropped.
    DanglingReference,
    /// A use of a reference into memory that a call may have moved or freed.
    StaleReference,
    /// A construct of another language that Ebe does not have.
    Foreign,
    /// An item that nothing reachable uses.
    DeadCode,
    /// A field whose value nothing reads.
    UnusedField,
    /// A variant that nothing constructs.
    UnusedVariant,
    /// A value given to a variable and never read.
    UnusedAssignment,
}

impl Code {
    /// The codes of warnings: what `[lints]` in `ebe.toml` can set.
    pub const WARNINGS: &[Code] = &[
        Code::UnusedVariable,
        Code::UnusedImport,
        Code::UnneededMut,
        Code::UnusedResult,
        Code::Unreachable,
        Code::Deprecated,
        Code::AvoidablePadding,
        Code::LargeEnumVariant,
        Code::BrokenDocLink,
        Code::MissingDocExample,
        Code::DanglingReference,
        Code::StaleReference,
        Code::DeadCode,
        Code::UnusedField,
        Code::UnusedVariant,
        Code::UnusedAssignment,
    ];
    /// The codes of errors, to say so when one is named where a warning is meant.
    const ERRORS: &[Code] = &[
        Code::UnknownName,
        Code::NotMut,
        Code::NonExhaustive,
        Code::MismatchedTypes,
        Code::NoMethod,
        Code::Private,
        Code::Foreign,
    ];

    pub fn is_warning(self) -> bool {
        Code::WARNINGS.contains(&self)
    }

    /// Whether `ebe doc` reports this warning, which has no place in a source file that
    /// `#[allow]` could cover.
    pub fn is_of_doc(self) -> bool {
        matches!(self, Code::BrokenDocLink | Code::MissingDocExample)
    }

    /// The warning called `name`, or why there is none.
    pub fn warning_named(name: &str) -> Result<Code, String> {
        if let Some(code) = Code::WARNINGS.iter().find(|c| c.as_str() == name) {
            return Ok(*code);
        }
        if Code::ERRORS.iter().any(|c| c.as_str() == name) {
            return Err(format!("`{name}` is the code of an error, and only warnings have levels"));
        }
        let known = Code::WARNINGS.iter().map(|c| c.as_str());
        Err(format!("`{name}` is not a warning code{}", did_you_mean(name, known)))
    }

    /// The name tools see: `unknown-name`, `not-mut`, ...
    pub fn as_str(self) -> &'static str {
        match self {
            Code::UnknownName => "unknown-name",
            Code::NotMut => "not-mut",
            Code::UnneededMut => "unneeded-mut",
            Code::UnusedVariable => "unused-variable",
            Code::UnusedImport => "unused-import",
            Code::NonExhaustive => "non-exhaustive",
            Code::Unreachable => "unreachable",
            Code::MismatchedTypes => "mismatched-types",
            Code::NoMethod => "no-method",
            Code::Private => "private",
            Code::Deprecated => "deprecated",
            Code::AvoidablePadding => "avoidable-padding",
            Code::LargeEnumVariant => "large-enum-variant",
            Code::UnusedResult => "unused-result",
            Code::BrokenDocLink => "broken-doc-link",
            Code::MissingDocExample => "missing-doc-example",
            Code::DanglingReference => "dangling-reference",
            Code::StaleReference => "stale-reference",
            Code::Foreign => "not-in-ebe",
            Code::DeadCode => "dead-code",
            Code::UnusedField => "unused-field",
            Code::UnusedVariant => "unused-variant",
            Code::UnusedAssignment => "unused-assignment",
        }
    }
}

/// What a tool needs to act on a diagnostic beyond its message. Which parts are there
/// depends on the code.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DiagData {
    /// The name the diagnostic is about: the unknown name, the variable, the method.
    pub name: Option<String>,
    /// The place a fix changes: the variable's name (where `mut` or `_` goes), the whole
    /// `use` to delete, the end of the arms of a `match`.
    pub span: Option<Span>,
    /// Paths that would bring the name or method into scope (`core::sync::Mutex`); the
    /// patterns a `match` misses; the expected and the found type.
    pub items: Vec<String>,
    /// The replacements of a fix that changes several places.
    pub edits: Vec<(Span, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Diagnostic {
    pub span: Span,
    pub severity: Severity,
    pub message: String,
    /// Other places in the same file that explain the problem, such as where a value that
    /// is used too late was moved.
    #[serde(default)]
    pub notes: Vec<(Span, String)>,
    #[serde(default)]
    pub code: Option<Code>,
    #[serde(default)]
    pub data: Option<Box<DiagData>>,
}

impl Diagnostic {
    pub fn error(span: Span, message: impl Into<String>) -> Self {
        Diagnostic {
            span,
            severity: Severity::Error,
            message: message.into(),
            notes: Vec::new(),
            code: None,
            data: None,
        }
    }
    /// A warning always has a code, which is what a user sets its level by.
    pub fn warning(code: Code, span: Span, message: impl Into<String>) -> Self {
        debug_assert!(code.is_warning(), "{code:?} is not the code of a warning");
        Diagnostic {
            span,
            severity: Severity::Warning,
            message: message.into(),
            notes: Vec::new(),
            code: Some(code),
            data: None,
        }
    }
    pub fn with_note(mut self, span: Span, message: impl Into<String>) -> Self {
        self.notes.push((span, message.into()));
        self
    }
    pub fn with_code(mut self, code: Code) -> Self {
        self.code = Some(code);
        self
    }
    pub fn with_data(mut self, data: DiagData) -> Self {
        self.data = Some(Box::new(data));
        self
    }
}

/// The candidate closest to `name`, when it is close enough to be a likely misspelling.
pub fn closest<'a>(name: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    /// Edits (insert, delete, replace, swap two neighbours) that turn `a` into `b`.
    fn distance(a: &str, b: &str) -> usize {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
        for (i, row) in d.iter_mut().enumerate() {
            row[0] = i;
        }
        for (j, cell) in d[0].iter_mut().enumerate() {
            *cell = j;
        }
        for i in 1..=a.len() {
            for j in 1..=b.len() {
                let change = d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
                d[i][j] = change.min(d[i - 1][j] + 1).min(d[i][j - 1] + 1);
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
                }
            }
        }
        d[a.len()][b.len()]
    }
    let limit = (name.chars().count() / 3).max(1);
    candidates
        .into_iter()
        .filter(|c| *c != name)
        .map(|c| (distance(name, c), c))
        .filter(|(d, _)| *d <= limit)
        .min_by_key(|(d, c)| (*d, c.len()))
        .map(|(_, c)| c)
}

/// ` ; did you mean ..?` for a diagnostic about an unknown name.
pub fn did_you_mean<'a>(name: &str, candidates: impl IntoIterator<Item = &'a str>) -> String {
    closest(name, candidates).map_or(String::new(), |c| format!("; did you mean `{c}`?"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum IntTy {
    I8,
    I16,
    I32,
    I64,
    Isize,
    U8,
    U16,
    U32,
    U64,
    Usize,
}

impl IntTy {
    pub fn bits(self) -> u32 {
        match self {
            IntTy::I8 | IntTy::U8 => 8,
            IntTy::I16 | IntTy::U16 => 16,
            IntTy::I32 | IntTy::U32 => 32,
            IntTy::I64 | IntTy::U64 => 64,
            IntTy::Isize | IntTy::Usize => crate::target::pointer_bytes() as u32 * 8,
        }
    }
    pub fn signed(self) -> bool {
        matches!(self, IntTy::I8 | IntTy::I16 | IntTy::I32 | IntTy::I64 | IntTy::Isize)
    }
    /// Smallest and largest value of the type.
    pub fn range(self) -> (i128, i128) {
        let bits = self.bits();
        if self.signed() {
            (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
        } else {
            (0, (1i128 << bits) - 1)
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            IntTy::I8 => "i8",
            IntTy::I16 => "i16",
            IntTy::I32 => "i32",
            IntTy::I64 => "i64",
            IntTy::Isize => "isize",
            IntTy::U8 => "u8",
            IntTy::U16 => "u16",
            IntTy::U32 => "u32",
            IntTy::U64 => "u64",
            IntTy::Usize => "usize",
        }
    }
    pub fn from_name(name: &str) -> Option<IntTy> {
        Some(match name {
            "i8" => IntTy::I8,
            "i16" => IntTy::I16,
            "i32" => IntTy::I32,
            "i64" => IntTy::I64,
            "isize" => IntTy::Isize,
            "u8" => IntTy::U8,
            "u16" => IntTy::U16,
            "u32" => IntTy::U32,
            "u64" => IntTy::U64,
            "usize" => IntTy::Usize,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum FloatTy {
    F32,
    F64,
}

impl FloatTy {
    pub fn name(self) -> &'static str {
        match self {
            FloatTy::F32 => "f32",
            FloatTy::F64 => "f64",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Ty {
    Int(IntTy),
    Float(FloatTy),
    Bool,
    Char,
    /// Borrowed UTF-8 view: pointer + length, copied by value.
    Str,
    Unit,
    Never,
    Adt(DefId, Vec<Ty>),
    /// `&T` (false) or `&mut T` (true).
    Ref(Box<Ty>, bool),
    /// Raw nullable pointer `*T`.
    Ptr(Box<Ty>),
    Array(Box<Ty>, u64),
    /// Borrowed view `[T]`: pointer + length, copied by value.
    /// A view of consecutive values: `[T]`, or `[mut T]` (`true`) which can be written through.
    Slice(Box<Ty>, bool),
    FnPtr(Vec<Ty>, Box<Ty>),
    /// Generic parameter of the enclosing item, by index.
    Param(u32),
    /// An associated type of a trait, for a type that is not known yet: `T::Item`. Once
    /// the type is known this is replaced by what its impl says the type is.
    Proj(Box<Proj>),
    /// `dyn Shape`: some type that implements the trait, known only when the program runs.
    /// A value of it has no size of its own and lives behind a pointer, which carries the
    /// table of the type's methods with it.
    Dyn(Box<DynTy>),
    /// `impl Shape` in the result of a function: one type, which the function's body
    /// chooses and its callers see only the traits of.
    Opaque(Box<OpaqueTy>),
    /// Inference variable; never survives type checking.
    Infer(u32),
    Error,
}

/// What a closure may be used for, which is a matter of what it captured, what its body
/// does with that, and how often it is called. Each kind is a type of its own in the core
/// library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ClosureKind {
    /// `|A| -> R`: may have captured anything.
    Plain,
    /// `send |A| -> R`: everything it captured is `Send`, so it can go to another thread.
    Send,
    /// `sync |A| -> R`: everything it captured is `Send` and `Sync` and its body only reads
    /// it, so several threads can call it at once.
    Sync,
    /// `once |A| -> R`: called at most once, so its body may give away what it captured.
    Once,
    /// `send once |A| -> R`: both `send` and `once`.
    SendOnce,
}

impl ClosureKind {
    pub const ALL: [ClosureKind; 5] = [
        ClosureKind::Plain,
        ClosureKind::Send,
        ClosureKind::Sync,
        ClosureKind::Once,
        ClosureKind::SendOnce,
    ];

    /// The struct of the core library that is a closure of this kind.
    pub fn type_name(self) -> &'static str {
        match self {
            ClosureKind::Plain => "Closure",
            ClosureKind::Send => "SendClosure",
            ClosureKind::Sync => "SyncClosure",
            ClosureKind::Once => "OnceClosure",
            ClosureKind::SendOnce => "SendOnceClosure",
        }
    }

    /// The words a type of this kind starts with, followed by a space.
    pub fn prefix(self) -> &'static str {
        match self {
            ClosureKind::Plain => "",
            ClosureKind::Send => "send ",
            ClosureKind::Sync => "sync ",
            ClosureKind::Once => "once ",
            ClosureKind::SendOnce => "send once ",
        }
    }

    /// The kind a type that starts with `words` has. `None` for words that name no kind.
    pub fn from_words(words: &[String]) -> Option<ClosureKind> {
        let words = words.iter().map(String::as_str);
        ClosureKind::ALL.into_iter().find(|kind| kind.prefix().split_whitespace().eq(words.clone()))
    }

    /// Whether a closure of this kind can be called one time only.
    pub fn is_once(self) -> bool {
        matches!(self, ClosureKind::Once | ClosureKind::SendOnce)
    }

    /// How much is asked of what the closure captured: nothing, `Send`, or `Send` and `Sync`.
    fn threads(self) -> u8 {
        match self {
            ClosureKind::Plain | ClosureKind::Once => 0,
            ClosureKind::Send | ClosureKind::SendOnce => 1,
            ClosureKind::Sync => 2,
        }
    }

    /// Whether a closure of this kind can be used where one of kind `wanted` is expected:
    /// one that asks more of itself can do what one that asks less can, and one that can be
    /// called any number of times can be called once.
    pub fn serves_as(self, wanted: ClosureKind) -> bool {
        self.threads() >= wanted.threads() && (!self.is_once() || wanted.is_once())
    }
}

/// A trait with its type arguments: `Shape`, `Add<f64>`. The type that implements it is
/// kept beside it, not inside.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TraitRef {
    pub trait_id: DefId,
    pub args: Vec<Ty>,
}

impl TraitRef {
    pub fn subst(&self, args: &[Ty]) -> TraitRef {
        TraitRef {
            trait_id: self.trait_id,
            args: self.args.iter().map(|a| a.subst(args)).collect(),
        }
    }
}

/// A trait as the type of a value: the trait, and what each of its associated types is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DynTy {
    pub trait_ref: TraitRef,
    pub assoc: Vec<Ty>,
}

/// The `index`-th `impl Trait` in the result of the function `def`, used with the type
/// arguments `args`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct OpaqueTy {
    pub def: DefId,
    pub index: u32,
    pub args: Vec<Ty>,
}

/// The `assoc`-th associated type of a trait, as `self_ty` implements it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Proj {
    pub self_ty: Ty,
    pub trait_ref: TraitRef,
    pub assoc: u32,
}

impl Ty {
    pub const USIZE: Ty = Ty::Int(IntTy::Usize);
    pub const U8: Ty = Ty::Int(IntTy::U8);
    pub const U64: Ty = Ty::Int(IntTy::U64);
    pub const I32: Ty = Ty::Int(IntTy::I32);
    pub const I64: Ty = Ty::Int(IntTy::I64);

    pub fn reference(inner: Ty, mutable: bool) -> Ty {
        Ty::Ref(Box::new(inner), mutable)
    }

    pub fn ptr(inner: Ty) -> Ty {
        Ty::Ptr(Box::new(inner))
    }

    pub fn is_error(&self) -> bool {
        matches!(self, Ty::Error)
    }

    pub fn is_integer(&self) -> bool {
        matches!(self, Ty::Int(_))
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, Ty::Int(_) | Ty::Float(_))
    }

    /// Scalars are passed and returned directly in registers. A pointer to a `dyn` value
    /// is two words and is not one.
    pub fn is_scalar(&self) -> bool {
        match self {
            Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::FnPtr(..) => true,
            Ty::Ref(inner, _) | Ty::Ptr(inner) => !matches!(**inner, Ty::Dyn(_)),
            _ => false,
        }
    }

    /// A reference or raw pointer to a `dyn` value: the address of the value and the
    /// address of the table of its type's methods.
    pub fn is_fat_pointer(&self) -> bool {
        matches!(self, Ty::Ref(inner, _) | Ty::Ptr(inner) if matches!(**inner, Ty::Dyn(_)))
    }

    /// Whether a `dyn` type is part of the type.
    pub fn has_dyn(&self) -> bool {
        self.any(&|t| matches!(t, Ty::Dyn(_)))
    }

    /// Replace generic parameters with the given arguments.
    pub fn subst(&self, args: &[Ty]) -> Ty {
        if args.is_empty() || !self.has_param() {
            return self.clone();
        }
        self.subst_inner(args)
    }

    fn subst_inner(&self, args: &[Ty]) -> Ty {
        match self {
            Ty::Param(i) => args.get(*i as usize).cloned().unwrap_or(Ty::Error),
            other => other.map_parts(&mut |t| t.subst_inner(args)),
        }
    }

    /// The same type with each of the types it is directly made from replaced by what `f`
    /// gives for it. A type that is made from no others is returned as it is.
    pub fn map_parts(&self, f: &mut impl FnMut(&Ty) -> Ty) -> Ty {
        match self {
            Ty::Adt(id, targs) => Ty::Adt(*id, targs.iter().map(&mut *f).collect()),
            Ty::Ref(t, m) => Ty::Ref(Box::new(f(t)), *m),
            Ty::Ptr(t) => Ty::Ptr(Box::new(f(t))),
            Ty::Array(t, n) => Ty::Array(Box::new(f(t)), *n),
            Ty::Slice(t, m) => Ty::Slice(Box::new(f(t)), *m),
            Ty::FnPtr(ps, r) => {
                let params = ps.iter().map(&mut *f).collect();
                Ty::FnPtr(params, Box::new(f(r)))
            }
            Ty::Proj(p) => {
                let self_ty = f(&p.self_ty);
                let args = p.trait_ref.args.iter().map(&mut *f).collect();
                Ty::Proj(Box::new(Proj {
                    self_ty,
                    trait_ref: TraitRef { trait_id: p.trait_ref.trait_id, args },
                    assoc: p.assoc,
                }))
            }
            Ty::Dyn(d) => {
                let args = d.trait_ref.args.iter().map(&mut *f).collect();
                let assoc = d.assoc.iter().map(&mut *f).collect();
                Ty::Dyn(Box::new(DynTy {
                    trait_ref: TraitRef { trait_id: d.trait_ref.trait_id, args },
                    assoc,
                }))
            }
            Ty::Opaque(o) => {
                let args = o.args.iter().map(&mut *f).collect();
                Ty::Opaque(Box::new(OpaqueTy { def: o.def, index: o.index, args }))
            }
            other => other.clone(),
        }
    }

    /// How deeply type constructors are nested: `i32` is 1, `Vec<Option<i32>>` is 3.
    pub fn depth(&self) -> usize {
        let child_max = match self {
            Ty::Adt(_, targs) => targs.iter().map(Ty::depth).max().unwrap_or(0),
            Ty::Ref(t, _) | Ty::Ptr(t) | Ty::Array(t, _) | Ty::Slice(t, _) => t.depth(),
            Ty::FnPtr(ps, r) => ps.iter().map(Ty::depth).max().unwrap_or(0).max(r.depth()),
            Ty::Proj(p) => {
                p.trait_ref.args.iter().map(Ty::depth).max().unwrap_or(0).max(p.self_ty.depth())
            }
            Ty::Dyn(d) => {
                d.trait_ref.args.iter().chain(d.assoc.iter()).map(Ty::depth).max().unwrap_or(0)
            }
            Ty::Opaque(o) => o.args.iter().map(Ty::depth).max().unwrap_or(0),
            _ => 0,
        };
        child_max + 1
    }

    pub fn walk(&self, f: &mut impl FnMut(&Ty)) {
        f(self);
        match self {
            Ty::Adt(_, targs) => targs.iter().for_each(|t| t.walk(f)),
            Ty::Ref(t, _) | Ty::Ptr(t) | Ty::Array(t, _) | Ty::Slice(t, _) => t.walk(f),
            Ty::FnPtr(ps, r) => {
                ps.iter().for_each(|t| t.walk(f));
                r.walk(f);
            }
            Ty::Proj(p) => {
                p.self_ty.walk(f);
                p.trait_ref.args.iter().for_each(|t| t.walk(f));
            }
            Ty::Dyn(d) => d.trait_ref.args.iter().chain(d.assoc.iter()).for_each(|t| t.walk(f)),
            Ty::Opaque(o) => o.args.iter().for_each(|t| t.walk(f)),
            _ => {}
        }
    }

    /// Short-circuiting predicate over `self` and all nested types.
    fn any(&self, pred: &impl Fn(&Ty) -> bool) -> bool {
        if pred(self) {
            return true;
        }
        match self {
            Ty::Adt(_, targs) => targs.iter().any(|t| t.any(pred)),
            Ty::Ref(t, _) | Ty::Ptr(t) | Ty::Array(t, _) | Ty::Slice(t, _) => t.any(pred),
            Ty::FnPtr(ps, r) => ps.iter().any(|t| t.any(pred)) || r.any(pred),
            Ty::Proj(p) => p.self_ty.any(pred) || p.trait_ref.args.iter().any(|t| t.any(pred)),
            Ty::Dyn(d) => {
                d.trait_ref.args.iter().any(|t| t.any(pred)) || d.assoc.iter().any(|t| t.any(pred))
            }
            Ty::Opaque(o) => o.args.iter().any(|t| t.any(pred)),
            _ => false,
        }
    }

    /// Whether an associated type that still has to be looked up is part of the type.
    pub fn has_proj(&self) -> bool {
        self.any(&|t| matches!(t, Ty::Proj(_)))
    }

    /// Whether an `impl Trait` type is part of the type.
    pub fn has_opaque(&self) -> bool {
        self.any(&|t| matches!(t, Ty::Opaque(_)))
    }

    pub fn has_param(&self) -> bool {
        self.any(&|t| matches!(t, Ty::Param(_)))
    }

    pub fn has_infer(&self) -> bool {
        self.any(&|t| matches!(t, Ty::Infer(_)))
    }

    pub fn has_error(&self) -> bool {
        self.any(&|t| matches!(t, Ty::Error))
    }
}

pub fn primitive_type(name: &str) -> Option<Ty> {
    if let Some(int) = IntTy::from_name(name) {
        return Some(Ty::Int(int));
    }
    Some(match name {
        "f32" => Ty::Float(FloatTy::F32),
        "f64" => Ty::Float(FloatTy::F64),
        "bool" => Ty::Bool,
        "char" => Ty::Char,
        "str" => Ty::Str,
        _ => return None,
    })
}

/// Literal value. Floats are stored as their bit pattern so the type is `Eq + Hash`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Lit {
    Int(i128),
    Float(u64),
    Bool(bool),
    Char(char),
    Str(String),
    /// NUL-terminated string literal `c"..."`, of type `*u8`.
    /// A C string, without its terminating NUL.
    CStr(Vec<u8>),
    /// The contents of a file put in the program by `include_str` (`text`, of type `str`)
    /// or `include_bytes` (of type `[u8]`), known by their hash: the bytes are read from
    /// the file when code is generated.
    Include {
        hash: [u8; 32],
        len: u64,
        text: bool,
    },
    Unit,
}

impl Lit {
    /// Human-readable source representation for docs and IDE hovers.
    pub fn display_text(&self) -> String {
        match self {
            Lit::Int(v) => v.to_string(),
            Lit::Float(bits) => format!("{:?}", f64::from_bits(*bits)),
            Lit::Bool(b) => b.to_string(),
            Lit::Char(c) => format!("{c:?}"),
            Lit::Str(s) => format!("{s:?}"),
            Lit::CStr(bytes) => format!("{:?}", String::from_utf8_lossy(bytes)),
            Lit::Include { len, text: true, .. } => format!("<{len} bytes of included text>"),
            Lit::Include { len, text: false, .. } => format!("<{len} included bytes>"),
            Lit::Unit => "()".to_string(),
        }
    }
}
