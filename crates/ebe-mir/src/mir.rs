//! MIR: a control-flow graph of simple statements over typed locals.
//!
//! MIR is generic (types may mention `Ty::Param`) and serialisable; it is the intermediate
//! representation stored in the cache. Monomorphisation substitutes type arguments at build
//! time.

use ebe_sema::hir::{AtomicOp, BinOp, IntOp, SimdOp, UnOp};
use ebe_sema::scope::Env;
use ebe_sema::ty::{DefId, Span, Ty};
use serde::{Deserialize, Serialize};

pub type LocalIdx = u32;
pub type BlockIdx = u32;

/// Local 0 is the return slot; locals `1..=arg_count` are the arguments.
pub const RETURN: LocalIdx = 0;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Body {
    pub def: DefId,
    pub name: String,
    pub generics: Vec<String>,
    pub locals: Vec<LocalDecl>,
    pub arg_count: u32,
    pub blocks: Vec<Block>,
    pub span: Span,
    /// Types in the body may contain associated types of its type parameters, which an
    /// instance of the body replaces by what they are.
    #[serde(default)]
    pub projections: bool,
    /// Which line of which file each statement is on, for debug information.
    #[serde(default)]
    pub lines: Lines,
    /// Receives its arguments and returns its result as C does: the C entry of a function
    /// whose pointers C may call (see [crate::mono::Instance::CEntry]).
    #[serde(default)]
    pub c_abi: bool,
    /// A reference made in this body may be used after it returns: the result can hold one, or
    /// a parameter is a `&mut` to what can.
    #[serde(default)]
    pub refs_may_leave: bool,
    /// Calls `const_assert` in this body. Checking those is part of instantiation, but
    /// most bodies have none, so the collector does not walk every block looking for one.
    #[serde(default)]
    pub const_asserts: bool,
}

/// Where a body is in its file: the file's logical name (`src/main.ebe`), and the offset at
/// which each line of the body starts, the first of them line `first_line`. Empty for code
/// the compiler made, which no file holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Lines {
    pub file: String,
    pub first_line: u32,
    pub starts: Vec<u32>,
}

impl Lines {
    /// The line the byte at `offset` of the file is on, or 0 when the body has no file.
    pub fn line_of(&self, offset: u32) -> u32 {
        if self.starts.is_empty() {
            return 0;
        }
        let i = self.starts.partition_point(|start| *start <= offset);
        self.first_line + i.saturating_sub(1) as u32
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LocalDecl {
    pub ty: Ty,
    pub name: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    /// Source span of each statement, parallel to `stmts`.
    pub spans: Vec<Span>,
    pub term: Term,
    pub term_span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)] // `Forget` is rare; boxing every assignment would cost more
pub enum Stmt {
    Assign(Place, Rvalue),
    /// Mark a local as moved-out without generating code (used after destructuring).
    Forget(LocalIdx),
    /// The scope of a local whose address was taken ends. A development build fills its storage
    /// with a pattern, so that a reference left behind reads the same every time.
    StorageDead(LocalIdx),
}

impl Body {
    /// Whether the function returns from the end of `block` without calling anything first,
    /// so that nothing can look at its frame any more.
    pub fn only_returns_after(&self, block: BlockIdx) -> bool {
        let mut at = block;
        // a chain of jumps, which the bound keeps from going around
        for _ in 0..self.blocks.len() {
            match &self.blocks[at as usize].term {
                Term::Return => return true,
                Term::Goto(next) => at = *next,
                _ => return false,
            }
        }
        false
    }
}

impl Stmt {
    /// Calls `f` with each local that the statement moves out of as a whole, and that the
    /// statement does not also write. The storage of such a local is dead.
    pub fn for_each_moved_out(&self, mut f: impl FnMut(LocalIdx)) {
        match self {
            Stmt::Forget(local) => f(*local),
            Stmt::StorageDead(_) => {}
            Stmt::Assign(dest, rvalue) => {
                let mut moved = |op: &Operand| op.moved_out(dest.local, &mut f);
                match rvalue {
                    Rvalue::Use(op) | Rvalue::Repeat(op, _) => moved(op),
                    Rvalue::Aggregate { fields, .. } | Rvalue::Array(fields) => {
                        fields.iter().for_each(moved)
                    }
                    _ => {}
                }
            }
        }
    }
}

impl Operand {
    /// Calls `f` with the local this operand moves out of, unless it is `written`.
    pub fn moved_out(&self, written: LocalIdx, f: &mut impl FnMut(LocalIdx)) {
        if let Operand::Move(place) = self
            && place.proj.is_empty()
            && place.local != written
        {
            f(place.local);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Proj {
    Field(u32),
    /// Field of an enum variant: (variant, field).
    VariantField(u32, u32),
    Deref,
    /// Element of an array, or of the memory a `[T]` view points at. The index is held in a
    /// `usize` local and has already been bounds-checked.
    Index(LocalIdx),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Place {
    pub local: LocalIdx,
    pub proj: Vec<Proj>,
}

impl Place {
    pub fn local(local: LocalIdx) -> Place {
        Place { local, proj: Vec::new() }
    }
    pub fn with(&self, proj: Proj) -> Place {
        let mut p = self.clone();
        p.proj.push(proj);
        p
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Const {
    Int(i128, Ty),
    /// f64 bit pattern plus the float type.
    Float(u64, Ty),
    Bool(bool),
    Char(char),
    Str(String),
    CStr(Vec<u8>),
    /// The contents of a file put in the program by `include_str` (a `str`, when `text`)
    /// or `include_bytes` (a `[u8]`). The code generator reads them by their hash.
    Include {
        hash: [u8; 32],
        len: u64,
        text: bool,
    },
    Unit,
    Fn(DefId, Vec<Ty>),
    /// The code of a closure: the function compiled from its body, which takes the captured
    /// variables as its first parameter. `params` includes that parameter.
    Closure {
        def: DefId,
        targs: Vec<Ty>,
        params: Vec<Ty>,
        ret: Ty,
    },
    VariantCtor(DefId, Vec<Ty>, Option<u32>),
    Null(Ty),
    SizeOf(Ty),
    AlignOf(Ty),
    /// `needs_drop::<T>()` and `is_copy::<T>()`: folded to a `Bool` once the type is known,
    /// when a generic function is compiled for it.
    NeedsDrop(Ty),
    IsCopy(Ty),
    /// `type_id::<T>()` and `type_name::<T>()` in a generic function: folded to an `Int` and a
    /// `Str` when it is compiled for a known type.
    TypeId(Ty),
    TypeName(Ty),
    /// Whether the function is built with debug assertions: decided when code is generated,
    /// from its configuration, so that the front end's results serve every profile.
    DebugAssertions,
    /// Whether the program is built with a development profile, whatever its packages'
    /// settings say: also decided when code is generated.
    DevelopmentBuild,
    /// `&core::reflect::TypeInfo`: the address of the description of a type, which is a
    /// `Static` generated during monomorphisation.
    TypeInfo(Ty),
    /// `&core::schema::SchemaInfo`: the OpenAPI 3.1 schema description of a type.
    SchemaInfo(Ty),
    /// `&core::schema::ApiInfo`: the OpenAPI 3.1 contract metadata of an `api` item.
    ApiInfo(DefId),
    /// The address of the table of methods the first type has as the second, a `dyn` type.
    /// The table is a `Static` generated during monomorphisation.
    Vtable(Ty, Ty),
    /// `*core::StaticBlock<T>`: the address of the memory of a `static` item, which holds
    /// its value once that is made. The memory is a writable `Static`.
    StaticBlock(DefId),
    /// `*T`: the address of the read-only data of a constant of a struct, enum, tuple or
    /// array type, a `Static` written during monomorphisation.
    ConstData(DefId),
    /// `*T`: the address of the read-only data of a `const { ... }` block evaluated during
    /// monomorphisation.
    ConstBlock(DefId, Vec<Ty>),
    /// `*T`: the address of a pure-const `static` promoted directly to read-only data.
    StaticData(DefId),
    /// `*str` or `*[u8]`: the address of what `[metadata]` says about the program being
    /// built, a `Static` of each program.
    AppInfo(ebe_sema::hir::AppField),
    /// `*u64`: the address of the counters of a function built with coverage, a writable
    /// `Static` of that symbol in the function's unit (see `passes::counter_symbol`). Only
    /// `passes::prepare` makes it, after monomorphisation.
    Counters(String),
}

/// A constant of any type, described without knowing how the type is laid out. The code
/// generator writes it as read-only data, shaped by the type it is a value of.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConstValue {
    Int(i128),
    /// The bits of an `f64`, written as the float type it is a value of.
    Float(u64),
    Bool(bool),
    /// A `str`: the text lives beside the constant.
    Str(String),
    /// A `[T]`: the elements live beside the constant.
    Slice(Vec<ConstValue>),
    /// A struct, by its fields in the order they are declared.
    Struct(Vec<ConstValue>),
    /// An enum, by its variant and that variant's fields.
    Variant(u32, Vec<ConstValue>),
    /// A reference to the description of a type.
    TypeInfo(Ty),
    /// A reference to the OpenAPI 3.1 schema description of a type.
    SchemaInfo(Ty),
    /// A reference to the OpenAPI 3.1 contract metadata of an `api` item.
    ApiInfo(DefId),
    /// The address of a function.
    FnAddr(crate::mono::Instance),
    /// The address of the method table of the first type as the second, a `dyn` type.
    Vtable(Ty, Ty),
    /// A null pointer.
    Null,
    SizeOf(Ty),
    AlignOf(Ty),
    /// Offset of a field of a struct (`None`) or of an enum variant.
    OffsetOf(Ty, Option<u32>, u32),
    /// Nothing but zeros, whatever the type.
    Zeroed,
    /// A `str` or `[u8]` of the contents of a file, which the code generator is handed by
    /// their hash.
    Include {
        hash: [u8; 32],
        len: u64,
    },
}

/// Data with a linker symbol: a value of type `ty`. It is read-only unless its symbol says
/// otherwise (see `is_writable_symbol`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Static {
    pub symbol: String,
    pub ty: Ty,
    pub value: ConstValue,
}

/// What the symbols of the memory of `static` items start with.
pub const STATIC_BLOCK_PREFIX: &str = "_Estatic_";

/// Whether the data behind a symbol is written to when the program runs: the memory of
/// a `static` item is, everything else the compiler emits is not. The name carries this so
/// that code which only refers to the data, from another object file, knows it too.
pub fn is_writable_symbol(symbol: &str) -> bool {
    symbol.starts_with(STATIC_BLOCK_PREFIX) || symbol.starts_with("_Econst_static_")
}

/// The type of the memory of a `static` item whose value is a `value`.
pub fn static_block_ty(env: &Env, value: &Ty) -> Ty {
    match env.core_type("StaticBlock") {
        Some(block) => Ty::Adt(block, vec![value.clone()]),
        None => Ty::Error,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Operand {
    /// Bitwise copy of a place.
    Copy(Place),
    /// Move out of a whole local (the projection is always empty).
    Move(Place),
    Const(Const),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Rvalue {
    Use(Operand),
    /// Address of a place.
    Ref(Place),
    /// Operation on primitive scalars.
    BinOp(BinOp, Operand, Operand),
    UnOp(UnOp, Operand),
    /// Cast from the first type to the second.
    Cast(Operand, Ty, Ty),
    Aggregate {
        ty: Ty,
        variant: Option<u32>,
        fields: Vec<Operand>,
    },
    Array(Vec<Operand>),
    Repeat(Operand, u64),
    Discriminant(Place),
    /// Length of a `str`, `[T]` or array place.
    Len(Place),
    /// Data pointer of a `str` or `[T]` value.
    DataPtr(Operand),
    /// A pointer to a `dyn` value of the second type, made of a pointer to a value of the
    /// first. The first may be a `dyn` type of a subtrait, which only shows for certain
    /// after type parameters are replaced.
    Unsize(Operand, Ty, Ty),
    /// Build a `str` or `[T]` view from a pointer and a length.
    MakeSlice {
        ptr: Operand,
        len: Operand,
    },
    /// `ptr + offset * size_of(elem)`.
    PtrOffset {
        ptr: Operand,
        offset: Operand,
        elem: Ty,
    },
    /// An operation on the `ty` value `ptr` points at that happens as one step for every
    /// thread. `args` are the values it takes; the result is the value from before, or
    /// nothing for a store.
    Atomic {
        op: AtomicOp,
        ty: Ty,
        ptr: Operand,
        args: Vec<Operand>,
    },
    /// An operation on integers of type `ty` that arithmetic does not express; see `IntOp`.
    Int {
        op: IntOp,
        ty: Ty,
        args: Vec<Operand>,
    },
    /// An operation on all four lanes of values of the `#[simd]` struct `ty` at once; what
    /// it gives has the type of the place it is assigned to. See `SimdOp`.
    Simd {
        op: SimdOp,
        ty: Ty,
        args: Vec<Operand>,
    },
    /// The frame pointer of the function, as a `*u8`.
    FrameAddress,
}

impl Rvalue {
    /// The place whose address or length is asked about, if the operation is one of those.
    pub fn place_mut(&mut self) -> Option<&mut Place> {
        match self {
            Rvalue::Ref(place) | Rvalue::Discriminant(place) | Rvalue::Len(place) => Some(place),
            _ => None,
        }
    }

    /// Calls `f` with each value the operation takes.
    pub fn for_each_operand<'a>(&'a self, f: &mut impl FnMut(&'a Operand)) {
        match self {
            Rvalue::Use(a)
            | Rvalue::UnOp(_, a)
            | Rvalue::Cast(a, _, _)
            | Rvalue::Repeat(a, _)
            | Rvalue::DataPtr(a)
            | Rvalue::Unsize(a, _, _) => f(a),
            Rvalue::BinOp(_, a, b)
            | Rvalue::MakeSlice { ptr: a, len: b }
            | Rvalue::PtrOffset { ptr: a, offset: b, .. } => {
                f(a);
                f(b);
            }
            Rvalue::Aggregate { fields, .. } | Rvalue::Array(fields) => fields.iter().for_each(f),
            Rvalue::Atomic { ptr, args, .. } => {
                f(ptr);
                args.iter().for_each(f);
            }
            Rvalue::Int { args, .. } | Rvalue::Simd { args, .. } => args.iter().for_each(f),
            Rvalue::Ref(_) | Rvalue::Discriminant(_) | Rvalue::Len(_) | Rvalue::FrameAddress => {}
        }
    }

    /// [Rvalue::for_each_operand], to change them.
    pub fn for_each_operand_mut(&mut self, f: &mut impl FnMut(&mut Operand)) {
        match self {
            Rvalue::Use(a)
            | Rvalue::UnOp(_, a)
            | Rvalue::Cast(a, _, _)
            | Rvalue::Repeat(a, _)
            | Rvalue::DataPtr(a)
            | Rvalue::Unsize(a, _, _) => f(a),
            Rvalue::BinOp(_, a, b)
            | Rvalue::MakeSlice { ptr: a, len: b }
            | Rvalue::PtrOffset { ptr: a, offset: b, .. } => {
                f(a);
                f(b);
            }
            Rvalue::Aggregate { fields, .. } | Rvalue::Array(fields) => {
                fields.iter_mut().for_each(f)
            }
            Rvalue::Atomic { ptr, args, .. } => {
                f(ptr);
                args.iter_mut().for_each(f);
            }
            Rvalue::Int { args, .. } | Rvalue::Simd { args, .. } => args.iter_mut().for_each(f),
            Rvalue::Ref(_) | Rvalue::Discriminant(_) | Rvalue::Len(_) | Rvalue::FrameAddress => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Glue {
    /// `fn(&T, &T) -> bool`
    Eq,
    /// `fn(&T, &T) -> i32`: negative, zero or positive as the first value orders before,
    /// with or after the second.
    Cmp,
    /// `fn(&T, &T) -> u32`, what the relational operators ask of a value that can hold a
    /// NaN: the number of the `Ordering` variant, or 3 when the two have no order.
    PartialCmp,
    /// `fn(&T, u64) -> u64`
    Hash,
    /// `fn(&T, &mut String)`
    Fmt,
    /// `fn(&T, &mut String)`, as `{:?}` shows a value: strings and characters quoted.
    Debug,
    /// `fn(&T) -> T`
    Clone,
    /// `fn(&mut T)`
    Drop,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Callee {
    Fn(DefId, Vec<Ty>),
    /// `<`, `<=`, `>` or `>=` on two references to values of a type that is not known yet,
    /// with a `bool` result. An instance replaces it, because what it does depends on
    /// whether the type can hold a NaN. Only generic bodies have it.
    Order(BinOp, Ty),
    /// A method as its trait declares it, in generic code that calls it for one of its type
    /// parameters. An instance of the code calls the method of the type it is made for:
    /// no trace of this is left by the time code is generated.
    TraitFn(DefId, Vec<Ty>),
    /// A call through a pointer the compiler made: to the code of a closure or to a method
    /// of a `dyn` value. Always Ebe's calling convention.
    Ptr(Operand),
    Glue(Glue, Ty),
    /// A call through a function pointer the program holds. When the pointer's type is
    /// C-shaped (`ebe_sema::scope::c_shaped`), the call follows C's calling convention.
    Value(Operand),
    /// `const_assert(cond, [msg])`: evaluated and removed during monomorphisation.
    /// `const_assert`, with the block where working out its condition begins.
    ConstAssert(BlockIdx),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Term {
    Goto(BlockIdx),
    Switch {
        value: Operand,
        cases: Vec<(u64, BlockIdx)>,
        default: BlockIdx,
    },
    Return,
    Unreachable,
    /// `target == None` means the call never returns.
    Call {
        callee: Callee,
        args: Vec<Operand>,
        dest: Place,
        target: Option<BlockIdx>,
    },
    /// Run the destructor of the value in `place` (if its type has one), then continue.
    Drop {
        place: Place,
        target: BlockIdx,
    },
}

impl Term {
    pub fn for_each_successor(&self, mut f: impl FnMut(BlockIdx)) {
        match self {
            Term::Goto(b) => f(*b),
            Term::Switch { cases, default, .. } => {
                for &(_, b) in cases {
                    f(b);
                }
                f(*default);
            }
            Term::Return | Term::Unreachable => {}
            Term::Call { target: Some(b), .. } => f(*b),
            Term::Call { target: None, .. } => {}
            Term::Drop { target, .. } => f(*target),
        }
    }

    pub fn successors(&self) -> Vec<BlockIdx> {
        let mut out = Vec::new();
        self.for_each_successor(|b| out.push(b));
        out
    }
}

impl Rvalue {
    /// `a op b` without overflow checks: for the arithmetic the compiler makes itself, which
    /// either wraps on purpose or cannot overflow.
    pub fn wrapping(op: IntOp, ty: Ty, a: Operand, b: Operand) -> Rvalue {
        Rvalue::Int { op, ty, args: vec![a, b] }
    }
}

/// Type of a place, given the types of the locals.
pub fn place_ty(locals: &[LocalDecl], place: &Place, env: &Env) -> Ty {
    let mut ty = locals[place.local as usize].ty.clone();
    for proj in &place.proj {
        ty = match (proj, &ty) {
            (Proj::Field(i), Ty::Adt(id, targs)) => env
                .adt(*id)
                .and_then(|a| a.fields(None).get(*i as usize))
                .map_or(Ty::Error, |f| f.ty.subst(targs)),
            (Proj::VariantField(v, i), Ty::Adt(id, targs)) => env
                .adt(*id)
                .and_then(|a| a.fields(Some(*v)).get(*i as usize))
                .map_or(Ty::Error, |f| f.ty.subst(targs)),
            (Proj::Deref, Ty::Ref(inner, _) | Ty::Ptr(inner)) => (**inner).clone(),
            (Proj::Index(_), Ty::Array(elem, _) | Ty::Slice(elem, _)) => (**elem).clone(),
            (Proj::Index(_), Ty::Str) => Ty::U8,
            _ => Ty::Error,
        };
    }
    ty
}

pub fn operand_ty(locals: &[LocalDecl], op: &Operand, env: &Env) -> Ty {
    match op {
        Operand::Copy(p) | Operand::Move(p) => place_ty(locals, p, env),
        Operand::Const(c) => const_ty(c, env),
    }
}

pub fn const_ty(c: &Const, env: &Env) -> Ty {
    match c {
        Const::Int(_, ty) | Const::Float(_, ty) | Const::Null(ty) => ty.clone(),
        Const::Bool(_)
        | Const::DebugAssertions
        | Const::DevelopmentBuild
        | Const::NeedsDrop(_)
        | Const::IsCopy(_) => Ty::Bool,
        Const::Char(_) => Ty::Char,
        Const::Str(_) | Const::TypeName(_) => Ty::Str,
        Const::TypeId(_) => Ty::U64,
        Const::CStr(_) => Ty::ptr(Ty::U8),
        Const::Include { text: true, .. } => Ty::Str,
        Const::Include { text: false, .. } => Ty::Slice(Box::new(Ty::U8), false),
        Const::Unit => Ty::Unit,
        Const::SizeOf(_) | Const::AlignOf(_) => Ty::USIZE,
        Const::TypeInfo(_) => match env.reflect_type("TypeInfo") {
            Some(info) => Ty::reference(Ty::Adt(info, Vec::new()), false),
            None => Ty::Error,
        },
        Const::SchemaInfo(_) => match env.schema_type("SchemaInfo") {
            Some(info) => Ty::reference(Ty::Adt(info, Vec::new()), false),
            None => Ty::Error,
        },
        Const::ApiInfo(_) => match env.schema_type("ApiInfo") {
            Some(info) => Ty::reference(Ty::Adt(info, Vec::new()), false),
            None => Ty::Error,
        },
        Const::Vtable(..) => Ty::ptr(Ty::U8),
        Const::Counters(_) => Ty::ptr(Ty::U64),
        Const::StaticBlock(id) => match env.static_sig(*id) {
            Some(sig) => Ty::ptr(static_block_ty(env, &sig.ty)),
            None => Ty::Error,
        },
        Const::AppInfo(field) => Ty::ptr(field.ty()),
        Const::ConstData(id) => match env.const_sig(*id) {
            Some(sig) => Ty::ptr(sig.ty.clone()),
            None => Ty::Error,
        },
        Const::ConstBlock(..) => Ty::ptr(Ty::U8),
        Const::StaticData(id) => match env.static_sig(*id) {
            Some(sig) => Ty::ptr(sig.ty.clone()),
            None => Ty::Error,
        },
        Const::Closure { params, ret, .. } => Ty::FnPtr(params.clone(), Box::new(ret.clone())),
        Const::Fn(id, targs) => env.fn_sig(*id).map_or(Ty::Error, |s| {
            let ty = s.fn_ptr_ty().subst(targs);
            if s.has_proj { ebe_sema::traits::normalize(env, &[], None, &ty) } else { ty }
        }),
        Const::VariantCtor(adt, targs, variant) => {
            let params = env
                .adt(*adt)
                .map(|a| a.fields(*variant).iter().map(|f| f.ty.subst(targs)).collect())
                .unwrap_or_default();
            Ty::FnPtr(params, Box::new(Ty::Adt(*adt, targs.clone())))
        }
    }
}
