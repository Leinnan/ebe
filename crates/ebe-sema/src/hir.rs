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
    /// For a function that returns `impl Trait`: the types the body puts behind them.
    pub hidden: Vec<Option<Ty>>,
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
    /// A `once` closure: its body takes the captured variables over, and may give them away.
    pub once: bool,
    /// The parameter the closure was passed to, when that one may call it more than once:
    /// what a capture that is given away is reported with.
    pub asked: Option<String>,
}

/// The type a closure's captured variables travel in: a core `TupleN` of them, and past
/// [crate::scope::MAX_TUPLE] of them a `Tuple8` of the first seven and, last, the same of the
/// rest. `core_type` finds a core type by name. `None` without the core library or captures.
pub fn captures_ty(tys: &[Ty], core_type: &dyn Fn(&str) -> Option<DefId>) -> Option<Ty> {
    let most = crate::scope::MAX_TUPLE;
    if tys.is_empty() {
        return None;
    }
    if tys.len() <= most {
        return core_type(&format!("Tuple{}", tys.len())).map(|t| Ty::Adt(t, tys.to_vec()));
    }
    let rest = captures_ty(&tys[most - 1..], core_type)?;
    let mut fields = tys[..most - 1].to_vec();
    fields.push(rest);
    core_type(&format!("Tuple{most}")).map(|t| Ty::Adt(t, fields))
}

/// The fields to follow from [captures_ty]'s tuple to captured variable `index` of `count`.
pub fn capture_path(index: usize, count: usize) -> Vec<u32> {
    let most = crate::scope::MAX_TUPLE;
    let (mut index, mut count) = (index, count);
    let mut path = Vec::new();
    while count > most && index >= most - 1 {
        path.push((most - 1) as u32);
        index -= most - 1;
        count -= most - 1;
    }
    path.push(index as u32);
    path
}

/// The id a closure's body is compiled under: closure number `index` of function `parent`.
pub fn closure_def(parent: DefId, index: u32) -> DefId {
    DefId { file: parent.file, index: 0x8000_0000 | (parent.index << 10) | (index & 0x3ff) }
}

/// The function a closure's body belongs to, when `def` is the id of one.
pub fn closure_owner(def: DefId) -> Option<DefId> {
    (def.index & 0x8000_0000 != 0)
        .then_some(DefId { file: def.file, index: (def.index & 0x7fff_ffff) >> 10 })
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

    /// Calls `f` on every type the body holds.
    pub fn map_types(&mut self, f: &mut impl FnMut(&mut Ty)) {
        f(&mut self.ret_ty);
        for local in &mut self.locals {
            f(&mut local.ty);
        }
        for pat in &mut self.pats {
            f(&mut pat.ty);
        }
        for e in &mut self.exprs {
            f(&mut e.ty);
            match &mut e.kind {
                ExprKind::Call {
                    callee:
                        Callee::Fn(_, targs) | Callee::TraitFn(_, targs) | Callee::Builtin(_, targs),
                    ..
                }
                | ExprKind::FnRef(_, targs)
                | ExprKind::GenericConst(_, targs)
                | ExprKind::VariantCtor { targs, .. }
                | ExprKind::Adt { targs, .. }
                | ExprKind::AdtUpdate { targs, .. }
                | ExprKind::Try { wrap: Some((_, targs, _)), .. } => {
                    targs.iter_mut().for_each(&mut *f)
                }
                _ => {}
            }
        }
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
    /// `const_assert(cond)` or `const_assert(cond, "msg")`: fails compilation if `cond` is false.
    ConstAssert,
    /// `size_of::<T>() -> usize`
    SizeOf,
    /// `debug_assertions() -> bool`: whether the code is built with debug assertions: in a
    /// development build, unless its profile turns them off for its package.
    DebugAssertions,
    /// `align_of::<T>() -> usize`
    AlignOf,
    /// `needs_drop::<T>() -> bool`: whether dropping a `T` does anything, decided for each
    /// type a generic function is compiled for.
    NeedsDrop,
    /// `is_copy::<T>() -> bool`: whether a `T` is copied rather than moved, so that copying its
    /// bytes is a clone of it.
    IsCopy,
    /// `type_id::<T>() -> u64`: a number for the type, the same in every build and equal to
    /// its `TypeInfo.id` when it is `#[reflect]`: the hash of its full path.
    TypeId,
    /// `type_name::<T>() -> str`: the type's full path, as `core::string::String`.
    TypeName,
    /// `type_info::<T>() -> &core::reflect::TypeInfo`: the description of a `#[reflect]` type.
    TypeInfo,
    /// `schema_info::<T>() -> &core::schema::SchemaInfo`: OpenAPI 3.1 schema description of `T`.
    SchemaInfo,
    /// `openapi_json::<Api>() -> str`: compile-time OpenAPI 3.1.0 JSON for an `api` contract.
    OpenApiJson,
    /// `api_info::<Api>() -> &core::schema::ApiInfo`: static route & schema metadata for an `api`.
    ApiInfo,
    /// `Email::parse(raw: Base) -> Result<Email, core::schema::ValidationError>`: validate and construct a `schema` newtype.
    SchemaParse,
    /// `Email::from_str(s: str) -> Result<Email, core::schema::ValidationError>`: construct a `String`-backed `schema` newtype from `str`.
    SchemaFromStr,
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
    /// `frame_address() -> *u8`: the frame pointer of the function it is written in. Both
    /// code generators keep frame pointers, so the saved frame pointer and return address
    /// of the caller sit at the two words it points at.
    FrameAddress,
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
    /// `simd_add::<V>(a: V, b: V) -> V` and the other operations on all four lanes of a
    /// `#[simd]` struct at once; `core::simd` builds its types on them.
    Simd(SimdOp),
    /// `E::from_number(n) -> Option<E>` for an enum `E` whose variants hold nothing: the
    /// variant `n` is the number of, if there is one. The type argument is `E`.
    EnumFromNumber,
    /// `app_name() -> str` and the others: what `[metadata]` in `ebe.toml` says about the
    /// program being built, for `core::app`.
    AppInfo(AppField),
    /// `development_build() -> bool`: whether the program is built with `dev` or a profile
    /// that inherits from it, whatever its packages' settings say.
    DevelopmentBuild,
}

/// What `core::app` can tell about the program it is in.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum AppField {
    Name,
    Id,
    Version,
    /// The icon, as a PNG; empty when there is none.
    Icon,
    /// Who makes the program; empty when `[metadata]` does not say.
    Organization,
}

impl AppField {
    pub const ALL: [(AppField, &'static str); 5] = [
        (AppField::Name, "app_name"),
        (AppField::Id, "app_id"),
        (AppField::Version, "app_version"),
        (AppField::Icon, "app_icon_png"),
        (AppField::Organization, "app_organization"),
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
    /// `int_wrapping_add(a, b) -> T`: `a + b` without its high bits, also where the profile
    /// has `+` checked.
    WrappingAdd,
    WrappingSub,
    WrappingMul,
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
    pub const ALL: [IntOp; 13] = [
        IntOp::WrappingAdd,
        IntOp::WrappingSub,
        IntOp::WrappingMul,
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
            IntOp::WrappingAdd => "int_wrapping_add",
            IntOp::WrappingSub => "int_wrapping_sub",
            IntOp::WrappingMul => "int_wrapping_mul",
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
            IntOp::WrappingAdd | IntOp::WrappingSub | IntOp::WrappingMul => 2,
            IntOp::LeadingZeros | IntOp::TrailingZeros | IntOp::CountOnes | IntOp::SwapBytes => 1,
        }
    }

    /// The type of the result, for integers of type `t`.
    pub fn result(self, t: &Ty) -> Ty {
        match self {
            IntOp::AddOverflows | IntOp::SubOverflows | IntOp::MulOverflows => Ty::Bool,
            IntOp::LeadingZeros | IntOp::TrailingZeros | IntOp::CountOnes => Ty::Int(IntTy::U32),
            IntOp::MulHigh | IntOp::RotateLeft | IntOp::RotateRight | IntOp::SwapBytes => t.clone(),
            IntOp::WrappingAdd | IntOp::WrappingSub | IntOp::WrappingMul => t.clone(),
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

/// An operation on the four lanes of a `#[simd]` struct at once, which the processor does
/// with one instruction where it has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum SimdOp {
    Add,
    Sub,
    Mul,
    /// Lanes of numbers with a fraction only.
    Div,
    /// A lane that is NaN gives NaN.
    Min,
    Max,
    /// Lanes of integers only, as are `Or` and `Xor`.
    And,
    Or,
    Xor,
    Neg,
    Abs,
    Sqrt,
    Floor,
    Ceil,
    Trunc,
    /// To the nearest whole number, halves to the even one.
    RoundEven,
    /// `simd_mul_add(a, b, c)`: `a * b + c`, in one step where the processor can.
    MulAdd,
    /// `simd_eq::<V, M>(a, b) -> M`: a lane of all ones where the lanes compare so, of zeros
    /// where they do not, as do the other comparisons; `M` has lanes of integers.
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// `simd_select::<V, M>(mask: M, a: V, b: V) -> V`: the bits of `a` where `mask` has
    /// ones, of `b` where it has zeros.
    Select,
    /// `simd_splat::<V>(lane) -> V`: four times the same value.
    Splat,
    /// `simd_cast::<V, R>(v) -> R`: each lane converted as `as` converts it; numbers too
    /// big for an integer lane give its largest or smallest value, NaN gives zero.
    Cast,
    /// `simd_bits::<V, R>(v) -> R`: the same bits, seen as lanes of another type.
    Bits,
}

/// Which lanes a SIMD operation works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimdLanes {
    Any,
    Float,
    Int,
}

/// What a SIMD operation gives: a value of the type it works on, or of a type of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimdResult {
    Same,
    Other,
}

impl SimdOp {
    pub const ALL: [SimdOp; 27] = [
        SimdOp::Add,
        SimdOp::Sub,
        SimdOp::Mul,
        SimdOp::Div,
        SimdOp::Min,
        SimdOp::Max,
        SimdOp::And,
        SimdOp::Or,
        SimdOp::Xor,
        SimdOp::Neg,
        SimdOp::Abs,
        SimdOp::Sqrt,
        SimdOp::Floor,
        SimdOp::Ceil,
        SimdOp::Trunc,
        SimdOp::RoundEven,
        SimdOp::MulAdd,
        SimdOp::Eq,
        SimdOp::Ne,
        SimdOp::Lt,
        SimdOp::Le,
        SimdOp::Gt,
        SimdOp::Ge,
        SimdOp::Select,
        SimdOp::Splat,
        SimdOp::Cast,
        SimdOp::Bits,
    ];

    /// The name of the built-in function.
    pub fn name(self) -> &'static str {
        match self {
            SimdOp::Add => "simd_add",
            SimdOp::Sub => "simd_sub",
            SimdOp::Mul => "simd_mul",
            SimdOp::Div => "simd_div",
            SimdOp::Min => "simd_min",
            SimdOp::Max => "simd_max",
            SimdOp::And => "simd_and",
            SimdOp::Or => "simd_or",
            SimdOp::Xor => "simd_xor",
            SimdOp::Neg => "simd_neg",
            SimdOp::Abs => "simd_abs",
            SimdOp::Sqrt => "simd_sqrt",
            SimdOp::Floor => "simd_floor",
            SimdOp::Ceil => "simd_ceil",
            SimdOp::Trunc => "simd_trunc",
            SimdOp::RoundEven => "simd_round_even",
            SimdOp::MulAdd => "simd_mul_add",
            SimdOp::Eq => "simd_eq",
            SimdOp::Ne => "simd_ne",
            SimdOp::Lt => "simd_lt",
            SimdOp::Le => "simd_le",
            SimdOp::Gt => "simd_gt",
            SimdOp::Ge => "simd_ge",
            SimdOp::Select => "simd_select",
            SimdOp::Splat => "simd_splat",
            SimdOp::Cast => "simd_cast",
            SimdOp::Bits => "simd_bits",
        }
    }

    /// How many values it takes.
    pub fn operands(self) -> usize {
        match self {
            SimdOp::Neg
            | SimdOp::Abs
            | SimdOp::Sqrt
            | SimdOp::Floor
            | SimdOp::Ceil
            | SimdOp::Trunc
            | SimdOp::RoundEven
            | SimdOp::Splat
            | SimdOp::Cast
            | SimdOp::Bits => 1,
            SimdOp::MulAdd | SimdOp::Select => 3,
            _ => 2,
        }
    }

    pub fn lanes(self) -> SimdLanes {
        match self {
            SimdOp::Div
            | SimdOp::Sqrt
            | SimdOp::Floor
            | SimdOp::Ceil
            | SimdOp::Trunc
            | SimdOp::RoundEven
            | SimdOp::MulAdd => SimdLanes::Float,
            SimdOp::And | SimdOp::Or | SimdOp::Xor => SimdLanes::Int,
            _ => SimdLanes::Any,
        }
    }

    pub fn result(self) -> SimdResult {
        match self {
            SimdOp::Eq
            | SimdOp::Ne
            | SimdOp::Lt
            | SimdOp::Le
            | SimdOp::Gt
            | SimdOp::Ge
            | SimdOp::Cast
            | SimdOp::Bits => SimdResult::Other,
            _ => SimdResult::Same,
        }
    }

    /// Whether it names a second type: what it gives, or the mask `simd_select` takes.
    pub fn two_types(self) -> bool {
        self.result() == SimdResult::Other || self == SimdOp::Select
    }

    /// Whether it compares two values lane by lane.
    pub fn is_comparison(self) -> bool {
        matches!(self, SimdOp::Eq | SimdOp::Ne | SimdOp::Lt | SimdOp::Le | SimdOp::Gt | SimdOp::Ge)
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
    /// The function that constructs a variant, or a tuple struct when `variant` is `None`.
    VariantCtor {
        adt: DefId,
        targs: Vec<Ty>,
        variant: Option<u32>,
    },
    /// Struct literal or enum variant construction; fields in declaration order.
    Adt {
        adt: DefId,
        targs: Vec<Ty>,
        variant: Option<u32>,
        fields: Vec<ExprId>,
    },
    /// `S { a: .., ..base }`: a struct literal whose fields not named (`None`, in declaration
    /// order) are taken from `base`, a value of the same type. The named fields are made
    /// first, then `base`.
    AdtUpdate {
        adt: DefId,
        targs: Vec<Ty>,
        fields: Vec<Option<ExprId>>,
        base: ExprId,
    },
    Block {
        stmts: Vec<Stmt>,
        tail: Option<ExprId>,
    },
    /// `const { ... }`: before extraction into a standalone `Body`.
    ConstBlock(ExprId),
    /// Reference to an extracted `const { ... }` body, evaluated at compile time during MIR monomorphization.
    ConstBlockRef(DefId),
    /// Reference to a generic associated `const` (`B::<i64>::ALIGN`), evaluated at compile time during MIR monomorphization.
    GenericConst(DefId, Vec<Ty>),
    If {
        cond: ExprId,
        then: ExprId,
        els: Option<ExprId>,
    },
    Match {
        scrutinee: ExprId,
        arms: Vec<Arm>,
    },
    While {
        cond: ExprId,
        body: ExprId,
    },
    Loop {
        body: ExprId,
    },
    ForRange {
        var: LocalId,
        start: ExprId,
        end: ExprId,
        inclusive: bool,
        body: ExprId,
    },
    /// Iterate a `[T]` value. `by_ref` binds `&T` / `&mut T` instead of copying elements.
    ForEach {
        var: LocalId,
        slice: ExprId,
        by_ref: Option<bool>,
        body: ExprId,
    },
    Return(Option<ExprId>),
    /// A constant of a struct, enum, tuple or array type: read-only data that is read where it
    /// is, and copied when its value is used.
    ConstData(DefId),
    /// Leave the loop `depth` loops out from the innermost (0), with the value of a `loop`.
    Break {
        depth: u32,
        value: Option<ExprId>,
    },
    /// Go on with the next round of the loop `depth` loops out.
    Continue {
        depth: u32,
    },
    Unary(UnOp, ExprId),
    Binary(BinOp, ExprId, ExprId),
    /// Short-circuiting `&&` (`and == true`) or `||`.
    Logic {
        and: bool,
        lhs: ExprId,
        rhs: ExprId,
    },
    Assign {
        place: ExprId,
        value: ExprId,
    },
    /// `place op= value`. On numbers the operator is built in. On another type `call` is a
    /// call without arguments that only names the method to use, as in `Add::add`: the old
    /// value and `value` go in, and what comes back is the new value of the place.
    AssignOp {
        op: BinOp,
        place: ExprId,
        value: ExprId,
        call: Option<ExprId>,
    },
    Call {
        callee: Callee,
        args: Vec<ExprId>,
    },
    /// Field of a struct place; auto-deref is made explicit with `Deref`.
    Field {
        base: ExprId,
        index: u32,
    },
    /// Element of an array place or of a `[T]` value.
    Index {
        base: ExprId,
        index: ExprId,
    },
    /// `|params| body`: closure number `index` of this function. `captures` are the
    /// variables it takes with it, by value.
    Closure {
        index: u32,
        captures: Vec<LocalId>,
    },
    /// Call of a closure value.
    CallClosure {
        f: ExprId,
        args: Vec<ExprId>,
    },
    /// `base[start..end]`: part of a `str` or `[T]` value, as a view of the same kind.
    /// A missing bound is the start or the end of `base`.
    SubSlice {
        base: ExprId,
        start: Option<ExprId>,
        end: Option<ExprId>,
        inclusive: bool,
    },
    Deref(ExprId),
    Ref {
        expr: ExprId,
        mutable: bool,
    },
    /// A pointer to a value turned into a pointer to a `dyn` value, or a `Box` of a value
    /// into a `Box` of a `dyn` value: the pointer is joined by the table of the methods of
    /// the type it points to, which is the type of `expr`.
    Unsize {
        expr: ExprId,
    },
    /// `&NAME` of a `static`: where its value is, made first if this is the first use.
    Static(DefId),
    /// A closure used as one of a kind that asks less of it, as a `send` closure where a
    /// plain one is expected: the same three pointers under another type.
    Retag {
        expr: ExprId,
    },
    Cast(ExprId),
    /// `expr?`. `wrap` names the error-enum variant used to convert the error, if any.
    Try {
        expr: ExprId,
        is_option: bool,
        wrap: Option<(DefId, Vec<Ty>, u32)>,
    },
    /// `specs` has one entry per placeholder, in order.
    Format {
        kind: FormatKind,
        pieces: Vec<String>,
        args: Vec<ExprId>,
        specs: Vec<FormatSpec>,
    },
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
    Bind {
        local: LocalId,
        by_ref: Option<bool>,
    },
    Lit(Lit),
    /// Enum variant (`variant == Some`) or struct pattern. Sub-patterns by field index; fields
    /// not listed are ignored.
    Adt {
        adt: DefId,
        variant: Option<u32>,
        fields: Vec<(u32, PatId)>,
    },
    /// Match through a reference: the inner pattern applies to the pointee.
    Deref(PatId),
    /// `a | b`: any of the alternatives. Alternatives bind nothing.
    Or(Vec<PatId>),
    /// `low..high` or `low..=high` over integers or characters.
    Range {
        low: Lit,
        high: Lit,
        inclusive: bool,
    },
    Error,
}

impl ExprKind {
    /// Place expressions denote memory locations and can be assigned to or borrowed in place.
    pub fn is_place(&self) -> bool {
        matches!(
            self,
            ExprKind::Local(_)
                | ExprKind::Field { .. }
                | ExprKind::Index { .. }
                | ExprKind::Deref(_)
                | ExprKind::ConstData(_)
        )
    }
}
