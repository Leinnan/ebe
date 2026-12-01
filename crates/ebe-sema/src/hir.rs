//! Typed, name-resolved function bodies produced by the type checker.
//!
//! HIR lives only in memory: it is lowered to MIR immediately, and MIR is what gets cached.

use crate::ty::{DefId, IntTy, Lit, Span, Ty};

pub type ExprId = u32;
pub type PatId = u32;
pub type LocalId = u32;

#[derive(Debug, Clone)]
pub struct Body {
    pub def: DefId,
    pub name: String,
    pub generics: Vec<String>,
    pub exprs: Vec<Expr>,
    pub pats: Vec<Pat>,
    pub locals: Vec<Local>,
    /// Locals bound to the function parameters, in order.
    pub params: Vec<LocalId>,
    pub root: ExprId,
    pub ret_ty: Ty,
    pub span: Span,
    /// Set when type checking reported errors; such bodies are not lowered further.
    pub has_errors: bool,
    /// Associated types that are still to be looked up may appear in the types: they are of
    /// type parameters, and are settled when the function is instantiated.
    pub has_proj: bool,
    /// Set for the body of a closure, which is compiled as a function of its own.
    pub closure: Option<ClosureBody>,
}

/// How the body of a closure reaches the variables it captured.
#[derive(Debug, Clone)]
pub struct ClosureBody {
    /// The function the closure is written in, which numbers its closures.
    pub owner: DefId,
    /// The first parameter: a pointer to the captured variables, which are stored as a
    /// tuple. Null when nothing is captured.
    pub env: LocalId,
    /// The captured variables of the enclosing function, in the order they are stored.
    pub captures: Vec<LocalId>,
}

/// The id a closure's body is compiled under: closure number `index` of function `parent`.
pub fn closure_def(parent: DefId, index: u32) -> DefId {
    DefId { file: parent.file, index: 0x8000_0000 | (parent.index << 10) | (index & 0x3ff) }
}

/// The function a closure's body belongs to, when `def` is the id of one.
pub fn closure_owner(def: DefId) -> Option<DefId> {
    (def.index & 0x8000_0000 != 0).then_some(DefId { file: def.file, index: (def.index & 0x7fff_ffff) >> 10 })
}

/// The most closures one function can contain.
pub const MAX_CLOSURES: usize = 0x400;

impl Body {
    pub fn expr(&self, id: ExprId) -> &Expr {
        &self.exprs[id as usize]
    }
    pub fn pat(&self, id: PatId) -> &Pat {
        &self.pats[id as usize]
    }
    pub fn local(&self, id: LocalId) -> &Local {
        &self.locals[id as usize]
    }
}

#[derive(Debug, Clone)]
pub struct Local {
    pub name: String,
    pub ty: Ty,
    pub mutable: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub ty: Ty,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl BinOp {
    pub fn is_comparison(self) -> bool {
        matches!(self, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum UnOp {
    Neg,
    Not,
}

/// Compiler-provided functions and methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Builtin {
    /// `size_of::<T>() -> usize`
    SizeOf,
    /// `align_of::<T>() -> usize`
    AlignOf,
    /// `type_info::<T>() -> &core::reflect::TypeInfo`: the description of a `#[reflect]` type.
    TypeInfo,
    /// `null::<T>() -> *T`
    Null,
    /// `slice_from_raw::<T>(ptr: *T, len: usize) -> [T]`, and `slice_from_raw_mut` for
    /// `[mut T]`.
    SliceFromRaw,
    /// `str_from_raw(ptr: *u8, len: usize) -> str`
    StrFromRaw,
    /// `hash_of::<T>(value: &T, state: u64) -> u64`
    HashOf,
    /// `forget::<T>(value: T)`: consume a value without running its destructor.
    Forget,
    /// `caller_location() -> str`: `file:line` of the call of the `#[track_caller]` function
    /// it is written in, or of itself elsewhere.
    CallerLocation,
    /// `drop_in_place::<T>(p: *T)`: drop the value `p` points at, where it is.
    DropInPlace,
    /// `fmt_into::<T>(value: &T, out: &mut String)`: append the formatted value.
    FmtInto,
    /// `debug_into::<T>(value: &T, out: &mut String)`: append the value as `{:?}` shows it.
    DebugInto,
    /// `x.clone()`; the argument is a reference to the value.
    Clone,
    /// `.len()` on `str`, `[T]` and arrays.
    Len,
    /// `.ptr()` on `str` and `[T]`.
    DataPtr,
    /// `.bytes()` on `str`.
    Bytes,
    /// `.as_slice()` on arrays; the argument is a reference to the array.
    ArrayAsSlice,
    /// `p.offset(n: isize)`
    PtrOffset,
    /// `p.add(n: usize)`
    PtrAdd,
    /// `p.read()`
    PtrRead,
    /// `p.write(value)`
    PtrWrite,
    /// `p.is_null()`
    PtrIsNull,
    /// `atomic_load::<T>(p: *T) -> T` and the other operations on memory that several
    /// threads use at once.
    Atomic(AtomicOp),
    /// `int_add_overflows::<T>(a: T, b: T) -> bool` and the other operations on integers that
    /// the processor has an instruction for; `core` builds the integer methods on them.
    Int(IntOp),
    /// `E::from_number(n) -> Option<E>` for an enum `E` whose variants hold nothing: the
    /// variant `n` is the number of, if there is one. The type argument is `E`.
    EnumFromNumber,
    /// `app_name() -> str` and the others: what `[metadata]` in `ebe.toml` says about the
    /// program being built, for `core::app`.
    AppInfo(AppField),
}

/// What `core::app` can tell about the program it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum AppField {
    Name,
    Id,
    Version,
    /// The icon, as a PNG; empty when there is none.
    Icon,
}

impl AppField {
    pub const ALL: [(AppField, &'static str); 4] = [
        (AppField::Name, "app_name"),
        (AppField::Id, "app_id"),
        (AppField::Version, "app_version"),
        (AppField::Icon, "app_icon_png"),
    ];

    /// The type of the value: `str`, or `[u8]` for the icon.
    pub fn ty(self) -> crate::ty::Ty {
        match self {
            AppField::Icon => crate::ty::Ty::Slice(Box::new(crate::ty::Ty::U8), false),
            _ => crate::ty::Ty::Str,
        }
    }
}

/// An operation on integers of any width that arithmetic does not express: whether a sum
/// overflows, how many bits are set, a rotation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum IntOp {
    /// `int_add_overflows(a, b) -> bool`: whether `a + b` wraps.
    AddOverflows,
    SubOverflows,
    MulOverflows,
    /// `int_mul_high(a, b) -> T`: the upper half of the product at twice the width.
    MulHigh,
    /// `int_leading_zeros(x) -> u32`
    LeadingZeros,
    TrailingZeros,
    CountOnes,
    /// `int_rotate_left(x, n: u32) -> T`
    RotateLeft,
    RotateRight,
    /// `int_swap_bytes(x) -> T`: the bytes in the other order.
    SwapBytes,
}

impl IntOp {
    pub const ALL: [IntOp; 10] = [
        IntOp::AddOverflows,
        IntOp::SubOverflows,
        IntOp::MulOverflows,
        IntOp::MulHigh,
        IntOp::LeadingZeros,
        IntOp::TrailingZeros,
        IntOp::CountOnes,
        IntOp::RotateLeft,
        IntOp::RotateRight,
        IntOp::SwapBytes,
    ];

    /// The name of the built-in function.
    pub fn name(self) -> &'static str {
        match self {
            IntOp::AddOverflows => "int_add_overflows",
            IntOp::SubOverflows => "int_sub_overflows",
            IntOp::MulOverflows => "int_mul_overflows",
            IntOp::MulHigh => "int_mul_high",
            IntOp::LeadingZeros => "int_leading_zeros",
            IntOp::TrailingZeros => "int_trailing_zeros",
            IntOp::CountOnes => "int_count_ones",
            IntOp::RotateLeft => "int_rotate_left",
            IntOp::RotateRight => "int_rotate_right",
            IntOp::SwapBytes => "int_swap_bytes",
        }
    }

    /// How many operands it takes: two integers, an integer and a `u32`, or one integer.
    pub fn operands(self) -> usize {
        match self {
            IntOp::AddOverflows | IntOp::SubOverflows | IntOp::MulOverflows | IntOp::MulHigh => 2,
            IntOp::RotateLeft | IntOp::RotateRight => 2,
            IntOp::LeadingZeros | IntOp::TrailingZeros | IntOp::CountOnes | IntOp::SwapBytes => 1,
        }
    }

    /// The type of the result, for integers of type `t`.
    pub fn result(self, t: &Ty) -> Ty {
        match self {
            IntOp::AddOverflows | IntOp::SubOverflows | IntOp::MulOverflows => Ty::Bool,
            IntOp::LeadingZeros | IntOp::TrailingZeros | IntOp::CountOnes => Ty::Int(IntTy::U32),
            IntOp::MulHigh | IntOp::RotateLeft | IntOp::RotateRight | IntOp::SwapBytes => t.clone(),
        }
    }

    /// Why a value of type `ty` cannot be operated on this way, if it cannot.
    pub fn problem(self, ty: &Ty) -> Option<&'static str> {
        match ty {
            Ty::Int(_) | Ty::Param(_) | Ty::Error | Ty::Never => None,
            _ => Some("an integer"),
        }
    }
}

/// An operation on a value in memory that happens as one step, whatever other threads do
/// to the same memory meanwhile. Every one of them is sequentially consistent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum AtomicOp {
    /// `atomic_load(p) -> T`
    Load,
    /// `atomic_store(p, value)`
    Store,
    /// `atomic_swap(p, value) -> T`: store, and give back what was there.
    Swap,
    /// `atomic_cas(p, expected, new) -> T`: store `new` if the memory holds `expected`;
    /// give back what was there either way.
    Cas,
    /// `atomic_add(p, value) -> T` and the like: change, and give back what was there.
    Add,
    Sub,
    And,
    Or,
    Xor,
}

impl AtomicOp {
    pub const ALL: [AtomicOp; 9] = [
        AtomicOp::Load,
        AtomicOp::Store,
        AtomicOp::Swap,
        AtomicOp::Cas,
        AtomicOp::Add,
        AtomicOp::Sub,
        AtomicOp::And,
        AtomicOp::Or,
        AtomicOp::Xor,
    ];

    /// The name of the built-in function.
    pub fn name(self) -> &'static str {
        match self {
            AtomicOp::Load => "atomic_load",
            AtomicOp::Store => "atomic_store",
            AtomicOp::Swap => "atomic_swap",
            AtomicOp::Cas => "atomic_cas",
            AtomicOp::Add => "atomic_add",
            AtomicOp::Sub => "atomic_sub",
            AtomicOp::And => "atomic_and",
            AtomicOp::Or => "atomic_or",
            AtomicOp::Xor => "atomic_xor",
        }
    }

    /// How many values the operation takes after the pointer.
    pub fn operands(self) -> usize {
        match self {
            AtomicOp::Load => 0,
            AtomicOp::Cas => 2,
            _ => 1,
        }
    }

    /// Why a value of type `ty` cannot be operated on this way, if it cannot. A type
    /// parameter is judged once it is known.
    pub fn problem(self, ty: &Ty) -> Option<&'static str> {
        match (self, ty) {
            (_, Ty::Int(_) | Ty::Param(_) | Ty::Error | Ty::Never) => None,
            (AtomicOp::Add | AtomicOp::Sub, _) => Some("an integer"),
            (_, Ty::Bool) => None,
            (AtomicOp::And | AtomicOp::Or | AtomicOp::Xor, _) => Some("an integer or a `bool`"),
            (_, Ty::Ptr(inner)) if !matches!(**inner, Ty::Dyn(_)) => None,
            _ => Some("an integer, a `bool` or a raw pointer"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Callee {
    Fn(DefId, Vec<Ty>),
    /// A method as its trait declares it, called for a type that is only known when the
    /// function around the call is used: the type, the trait's arguments, the method's own.
    TraitFn(DefId, Vec<Ty>),
    /// Call through a function pointer value.
    Ptr(ExprId),
    Builtin(Builtin, Vec<Ty>),
}

/// Where padding goes when a value is narrower than its field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
    Center,
}

/// How a placeholder asks for its value to be shown: `{:>8.2}`, `{:#x}`. The default is
/// plain `{}`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormatSpec {
    pub fill: Option<char>,
    pub align: Option<Align>,
    /// `#`: prefix `0x`, `0b` or `0o`.
    pub alternate: bool,
    /// `0`: pad with zeros after the sign.
    pub zero: bool,
    pub width: Option<u32>,
    /// Digits after the decimal point of a float.
    pub precision: Option<u32>,
    /// Base to print an integer in, and whether its letters are upper case.
    pub radix: Option<(u32, bool)>,
    /// `e` or `E`: a float in scientific notation, and whether the `E` is upper case.
    pub exp: Option<bool>,
    /// `?`: strings and characters in quotes, with their special characters escaped, inside
    /// values too (`["a", "b"]`). Everything else prints as with `{}`.
    pub debug: bool,
}

impl FormatSpec {
    /// Nothing to lay out: the value is written as it is, plainly or for debugging.
    pub fn is_plain(&self) -> bool {
        *self == FormatSpec { debug: self.debug, ..FormatSpec::default() }
    }

    /// Parse the text between `{:` and `}`.
    pub fn parse(text: &str) -> Option<FormatSpec> {
        let chars: Vec<char> = text.chars().collect();
        let align_of = |c: char| match c {
            '<' => Some(Align::Left),
            '>' => Some(Align::Right),
            '^' => Some(Align::Center),
            _ => None,
        };
        let mut spec = FormatSpec::default();
        let mut i = 0;
        if let Some(align) = chars.get(1).copied().and_then(align_of) {
            spec.fill = Some(chars[0]);
            spec.align = Some(align);
            i = 2;
        } else if let Some(align) = chars.first().copied().and_then(align_of) {
            spec.align = Some(align);
            i = 1;
        }
        if chars.get(i) == Some(&'#') {
            spec.alternate = true;
            i += 1;
        }
        if chars.get(i) == Some(&'0') {
            spec.zero = true;
            i += 1;
        }
        let number = |i: &mut usize| -> Option<u32> {
            let start = *i;
            while chars.get(*i).is_some_and(char::is_ascii_digit) {
                *i += 1;
            }
            (start < *i).then(|| chars[start..*i].iter().collect::<String>().parse().ok()).flatten()
        };
        spec.width = number(&mut i);
        if chars.get(i) == Some(&'.') {
            i += 1;
            spec.precision = Some(number(&mut i)?);
        }
        match chars.get(i) {
            Some('x') => spec.radix = Some((16, false)),
            Some('X') => spec.radix = Some((16, true)),
            Some('b') => spec.radix = Some((2, false)),
            Some('o') => spec.radix = Some((8, false)),
            Some('e') => {
                spec.exp = Some(false);
                i += 1;
            }
            Some('E') => {
                spec.exp = Some(true);
                i += 1;
            }
            Some('?') => {
                spec.debug = true;
                i += 1;
            }
            None => {}
            Some(_) => return None,
        }
        if spec.radix.is_some() {
            i += 1;
        }
        (i == chars.len()).then_some(spec)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatKind {
    Print,
    Println,
    Eprint,
    Eprintln,
    Format,
    Panic,
    /// `assert(cond, ...)`: the condition is the first argument.
    Assert,
    /// `format_into(out, ...)`: the `&mut String` to append to is the first argument.
    FormatInto,
    /// `assert_eq(left, right)` and `assert_ne(left, right)`.
    AssertEq,
    AssertNe,
}

#[derive(Debug, Clone)]
pub struct Arm {
    pub pat: PatId,
    /// `pattern if guard => ..`: the arm is only taken when the guard is true.
    pub guard: Option<ExprId>,
    pub body: ExprId,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Let { pat: PatId, init: Option<ExprId> },
    Expr(ExprId),
    Defer(ExprId),
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Lit(Lit),
    Local(LocalId),
    /// A function used as a value.
    FnRef(DefId, Vec<Ty>),
    /// A tuple-like enum variant used as a function value.
    VariantCtor { adt: DefId, targs: Vec<Ty>, variant: u32 },
    /// Struct literal or enum variant construction; fields in declaration order.
    Adt { adt: DefId, targs: Vec<Ty>, variant: Option<u32>, fields: Vec<ExprId> },
    Block { stmts: Vec<Stmt>, tail: Option<ExprId> },
    If { cond: ExprId, then: ExprId, els: Option<ExprId> },
    Match { scrutinee: ExprId, arms: Vec<Arm> },
    While { cond: ExprId, body: ExprId },
    Loop { body: ExprId },
    ForRange { var: LocalId, start: ExprId, end: ExprId, inclusive: bool, body: ExprId },
    /// Iterate a `[T]` value. `by_ref` binds `&T` / `&mut T` instead of copying elements.
    ForEach { var: LocalId, slice: ExprId, by_ref: Option<bool>, body: ExprId },
    Return(Option<ExprId>),
    /// A constant of a struct, enum, tuple or array type: read-only data that is read where it
    /// is, and copied when its value is used.
    ConstData(DefId),
    /// Leave the loop `depth` loops out from the innermost (0), with the value of a `loop`.
    Break { depth: u32, value: Option<ExprId> },
    /// Go on with the next round of the loop `depth` loops out.
    Continue { depth: u32 },
    Unary(UnOp, ExprId),
    Binary(BinOp, ExprId, ExprId),
    /// Short-circuiting `&&` (`and == true`) or `||`.
    Logic { and: bool, lhs: ExprId, rhs: ExprId },
    Assign { place: ExprId, value: ExprId },
    /// `place op= value`. On numbers the operator is built in. On another type `call` is a
    /// call without arguments that only names the method to use, as in `Add::add`: the old
    /// value and `value` go in, and what comes back is the new value of the place.
    AssignOp { op: BinOp, place: ExprId, value: ExprId, call: Option<ExprId> },
    Call { callee: Callee, args: Vec<ExprId> },
    /// Field of a struct place; auto-deref is made explicit with `Deref`.
    Field { base: ExprId, index: u32 },
    /// Element of an array place or of a `[T]` value.
    Index { base: ExprId, index: ExprId },
    /// `|params| body`: closure number `index` of this function. `captures` are the
    /// variables it takes with it, by value.
    Closure { index: u32, captures: Vec<LocalId> },
    /// Call of a closure value.
    CallClosure { f: ExprId, args: Vec<ExprId> },
    /// `base[start..end]`: part of a `str` or `[T]` value, as a view of the same kind.
    /// A missing bound is the start or the end of `base`.
    SubSlice { base: ExprId, start: Option<ExprId>, end: Option<ExprId>, inclusive: bool },
    Deref(ExprId),
    Ref { expr: ExprId, mutable: bool },
    /// A pointer to a value turned into a pointer to a `dyn` value, or a `Box` of a value
    /// into a `Box` of a `dyn` value: the pointer is joined by the table of the methods of
    /// the type it points to, which is the type of `expr`.
    Unsize { expr: ExprId },
    /// `&NAME` of a `static`: where its value is, made first if this is the first use.
    Static(DefId),
    /// A closure used as one of a kind that asks less of it, as a `send` closure where a
    /// plain one is expected: the same three pointers under another type.
    Retag { expr: ExprId },
    Cast(ExprId),
    /// `expr?`. `wrap` names the error-enum variant used to convert the error, if any.
    Try { expr: ExprId, is_option: bool, wrap: Option<(DefId, Vec<Ty>, u32)> },
    /// `specs` has one entry per placeholder, in order.
    Format { kind: FormatKind, pieces: Vec<String>, args: Vec<ExprId>, specs: Vec<FormatSpec> },
    Array(Vec<ExprId>),
    Repeat(ExprId, u64),
    Error,
}

#[derive(Debug, Clone)]
pub struct Pat {
    pub kind: PatKind,
    /// Type of the value this pattern is matched against.
    pub ty: Ty,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum PatKind {
    Wild,
    /// Bind the matched value; `by_ref` binds a reference to it instead.
    Bind { local: LocalId, by_ref: Option<bool> },
    Lit(Lit),
    /// Enum variant (`variant == Some`) or struct pattern. Sub-patterns by field index; fields
    /// not listed are ignored.
    Adt { adt: DefId, variant: Option<u32>, fields: Vec<(u32, PatId)> },
    /// Match through a reference: the inner pattern applies to the pointee.
    Deref(PatId),
    /// `a | b`: any of the alternatives. Alternatives bind nothing.
    Or(Vec<PatId>),
    /// `low..high` or `low..=high` over integers or characters.
    Range { low: Lit, high: Lit, inclusive: bool },
    Error,
}

impl ExprKind {
    /// Place expressions denote memory locations and can be assigned to or borrowed in place.
    pub fn is_place(&self) -> bool {
        matches!(
            self,
            ExprKind::Local(_) | ExprKind::Field { .. } | ExprKind::Index { .. } | ExprKind::Deref(_) | ExprKind::ConstData(_)
        )
    }
}
