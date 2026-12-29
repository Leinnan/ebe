//! Constant expressions: what a `const` item, an array length or an enum discriminant may be
//! written as, and how such an expression is turned into a value while compiling.

use ebe_syntax::ast;
use serde::{Deserialize, Serialize};

use crate::hir::BinOp;
use crate::item_tree::{TypeRef, lit_value, lower_type};
use crate::ty::{FloatTy, IntTy, Lit, Ty, primitive_type};

/// An expression made of literals, other constants and operators.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConstExpr {
    Lit(Lit),
    /// Another constant, or a constant of a number type such as `i32::MAX`.
    Path(Vec<String>),
    Neg(Box<ConstExpr>),
    Not(Box<ConstExpr>),
    Binary(BinOp, Box<ConstExpr>, Box<ConstExpr>),
    /// `&&` when `and`, otherwise `||`.
    Logic {
        and: bool,
        lhs: Box<ConstExpr>,
        rhs: Box<ConstExpr>,
    },
    Cast(Box<ConstExpr>, Box<TypeRef>),
    /// `Point { x: 1, y: 2 }`, `Point { x: 1, ..BASE }`, or a variant with named fields.
    Struct {
        path: Vec<String>,
        fields: Vec<(String, ConstExpr)>,
        base: Option<Box<ConstExpr>>,
    },
    /// `Pair(1, 2)`: a tuple struct, or a variant with fields by position.
    Call {
        path: Vec<String>,
        args: Vec<ConstExpr>,
    },
    /// `(1, "a")`
    Tuple(Vec<ConstExpr>),
    /// `[1, 2, 3]`
    Array(Vec<ConstExpr>),
    /// `[0; 16]`
    Repeat(Box<ConstExpr>, Box<ConstExpr>),
    /// `if cond { a } else { b }`
    If {
        cond: Box<ConstExpr>,
        then_br: Box<ConstExpr>,
        else_br: Box<ConstExpr>,
    },
    /// `ORIGIN.x` or `PAIR.0`
    Field(Box<ConstExpr>, String),
    /// `TABLE[i]`
    Index(Box<ConstExpr>, Box<ConstExpr>),
    /// `size_of::<T>()`
    SizeOf(Box<TypeRef>),
    /// `align_of::<T>()`
    AlignOf(Box<TypeRef>),
}

/// The value of a constant of a struct, enum, tuple or array type: built from the values of
/// its parts, in the order the type declares them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConstVal {
    Lit(Lit),
    /// A struct or a tuple (`variant` is `None`), or a variant of an enum, by its fields.
    Fields {
        variant: Option<u32>,
        fields: Vec<ConstVal>,
    },
    /// The elements of an array.
    Elems(Vec<ConstVal>),
}

/// The constant expression an AST expression spells, if it is one.
pub fn lower(expr: Option<ast::Expr>) -> Option<ConstExpr> {
    use ast::BinaryOp as B;
    Some(match expr? {
        ast::Expr::Literal(l) => ConstExpr::Lit(lit_value(l.kind().ok()?)),
        ast::Expr::Paren(p) => lower(p.expr())?,
        ast::Expr::Block(b) => {
            if b.stmts().next().is_some() {
                return None;
            }
            lower(b.tail_expr())?
        }
        ast::Expr::If(i) => {
            if i.let_cond().is_some() {
                return None;
            }
            let cond = Box::new(lower(i.cond())?);
            let then_block = i.then_branch()?;
            if then_block.stmts().next().is_some() {
                return None;
            }
            let then_br = Box::new(lower(then_block.tail_expr())?);
            let else_br = match i.else_branch()? {
                ast::ElseBranch::Block(b) => {
                    if b.stmts().next().is_some() {
                        return None;
                    }
                    Box::new(lower(b.tail_expr())?)
                }
                ast::ElseBranch::If(nested) => Box::new(lower(Some(ast::Expr::If(nested)))?),
            };
            ConstExpr::If { cond, then_br, else_br }
        }
        ast::Expr::Field(f) => {
            let base = Box::new(lower(f.receiver())?);
            let name = f.name_ref()?.text();
            ConstExpr::Field(base, name)
        }
        ast::Expr::Index(ix) => {
            let base = Box::new(lower(ix.base())?);
            let idx = Box::new(lower(ix.index())?);
            ConstExpr::Index(base, idx)
        }
        ast::Expr::Path(p) => {
            let segments: Option<Vec<String>> = p.path()?.segments().map(|s| s.text()).collect();
            ConstExpr::Path(segments.filter(|s| !s.is_empty())?)
        }
        ast::Expr::Prefix(p) => {
            let inner = Box::new(lower(p.expr())?);
            match p.op()? {
                ast::UnaryOp::Neg => ConstExpr::Neg(inner),
                ast::UnaryOp::Not => ConstExpr::Not(inner),
                ast::UnaryOp::Deref => return None,
            }
        }
        ast::Expr::Cast(c) => {
            ConstExpr::Cast(Box::new(lower(c.expr())?), Box::new(lower_type(c.ty())))
        }
        ast::Expr::Struct(s) => {
            let base = match s.base() {
                Some(b) => Some(Box::new(lower(b.expr())?)),
                None => None,
            };
            let path: Option<Vec<String>> = s.path()?.segments().map(|seg| seg.text()).collect();
            let mut fields = Vec::new();
            for field in s.fields() {
                let name = field.name_ref()?.text();
                fields.push((name, lower(field.expr())?));
            }
            ConstExpr::Struct { path: path?, fields, base }
        }
        ast::Expr::Call(c) => {
            let Some(ast::Expr::Path(callee)) = c.callee() else { return None };
            let path_node = callee.path()?;
            let segs: Vec<ast::PathSegment> = path_node.segments().collect();
            // `size_of::<T>()` and `align_of::<T>()`
            if segs.len() == 1
                && c.args().next().is_none()
                && let Some(name) = segs[0].text()
                && matches!(name.as_str(), "size_of" | "align_of")
                && let Some(ga) = segs[0].generic_args()
            {
                let mut tys = ga.types();
                if let (Some(ty), None) = (tys.next(), tys.next()) {
                    let lowered = Box::new(lower_type(Some(ty)));
                    return Some(if name == "size_of" {
                        ConstExpr::SizeOf(lowered)
                    } else {
                        ConstExpr::AlignOf(lowered)
                    });
                }
            }
            let path: Option<Vec<String>> = segs.iter().map(|seg| seg.text()).collect();
            let args: Option<Vec<ConstExpr>> = c.args().map(|a| lower(Some(a))).collect();
            ConstExpr::Call { path: path?, args: args? }
        }
        ast::Expr::Tuple(t) => {
            let items: Option<Vec<ConstExpr>> = t.exprs().map(|e| lower(Some(e))).collect();
            ConstExpr::Tuple(items?)
        }
        ast::Expr::Array(a) => {
            let items: Option<Vec<ConstExpr>> = a.exprs().map(|e| lower(Some(e))).collect();
            let mut items = items?;
            if a.is_repeat() {
                if items.len() != 2 {
                    return None;
                }
                let len = items.pop()?;
                ConstExpr::Repeat(Box::new(items.pop()?), Box::new(len))
            } else {
                ConstExpr::Array(items)
            }
        }
        ast::Expr::Bin(b) => {
            let (lhs, rhs) = (Box::new(lower(b.lhs())?), Box::new(lower(b.rhs())?));
            let op = match b.op()? {
                B::And => return Some(ConstExpr::Logic { and: true, lhs, rhs }),
                B::Or => return Some(ConstExpr::Logic { and: false, lhs, rhs }),
                B::Add => BinOp::Add,
                B::Sub => BinOp::Sub,
                B::Mul => BinOp::Mul,
                B::Div => BinOp::Div,
                B::Rem => BinOp::Rem,
                B::BitAnd => BinOp::BitAnd,
                B::BitOr => BinOp::BitOr,
                B::BitXor => BinOp::BitXor,
                B::Shl => BinOp::Shl,
                B::Shr => BinOp::Shr,
                B::Eq => BinOp::Eq,
                B::Ne => BinOp::Ne,
                B::Lt => BinOp::Lt,
                B::Le => BinOp::Le,
                B::Gt => BinOp::Gt,
                B::Ge => BinOp::Ge,
                B::Assign | B::AssignOp(_) => return None,
            };
            ConstExpr::Binary(op, lhs, rhs)
        }
        _ => return None,
    })
}

/// A constant every number type has, such as `i32::MAX` or `f64::INFINITY`.
pub fn primitive_const(ty: &str, name: &str) -> Option<(Lit, Ty)> {
    if let Some(int) = IntTy::from_name(ty) {
        let (min, max) = int.range();
        let value = match name {
            "MIN" => min,
            "MAX" => max,
            _ => return None,
        };
        return Some((Lit::Int(value), Ty::Int(int)));
    }
    let (float, max, epsilon) = match ty {
        "f32" => (FloatTy::F32, f32::MAX as f64, f32::EPSILON as f64),
        "f64" => (FloatTy::F64, f64::MAX, f64::EPSILON),
        _ => return None,
    };
    let value = match name {
        "MAX" => max,
        "MIN" => -max,
        "EPSILON" => epsilon,
        "INFINITY" => f64::INFINITY,
        "NEG_INFINITY" => f64::NEG_INFINITY,
        "NAN" => f64::NAN,
        "MIN_POSITIVE" if float == FloatTy::F32 => f32::MIN_POSITIVE as f64,
        "MIN_POSITIVE" => f64::MIN_POSITIVE,
        // the mathematical constants, rounded to the type when the value is made
        "PI" => std::f64::consts::PI,
        "TAU" => std::f64::consts::TAU,
        "E" => std::f64::consts::E,
        "FRAC_PI_2" => std::f64::consts::FRAC_PI_2,
        "FRAC_PI_3" => std::f64::consts::FRAC_PI_3,
        "FRAC_PI_4" => std::f64::consts::FRAC_PI_4,
        "SQRT_2" => std::f64::consts::SQRT_2,
        "LN_2" => std::f64::consts::LN_2,
        "LN_10" => std::f64::consts::LN_10,
        _ => return None,
    };
    Some((Lit::Float(value.to_bits()), Ty::Float(float)))
}

/// `value` as the integer type `int` holds it: the low bits, read with the type's sign.
fn wrap(value: i128, int: IntTy) -> i128 {
    let bits = int.bits();
    let low = (value as u128) & ((1u128 << bits) - 1);
    if int.signed() && low >> (bits - 1) == 1 { low as i128 - (1i128 << bits) } else { low as i128 }
}

fn describe(lit: &Lit) -> &'static str {
    match lit {
        Lit::Int(_) => "an integer",
        Lit::Float(_) => "a float",
        Lit::Bool(_) => "a `bool`",
        Lit::Char(_) => "a `char`",
        Lit::Str(_) => "a `str`",
        _ => "this value",
    }
}

fn symbol(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Rem => "%",
        BinOp::BitAnd => "&",
        BinOp::BitOr => "|",
        BinOp::BitXor => "^",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
    }
}

fn compare<T: PartialOrd>(op: BinOp, a: T, b: T) -> Option<bool> {
    Some(match op {
        BinOp::Eq => a == b,
        BinOp::Ne => a != b,
        BinOp::Lt => a < b,
        BinOp::Le => a <= b,
        BinOp::Gt => a > b,
        BinOp::Ge => a >= b,
        _ => return None,
    })
}

fn binary(op: BinOp, a: Lit, b: Lit) -> Result<Lit, String> {
    let overflow = || "this constant expression overflows".to_string();
    let unsupported = |a: &Lit, b: &Lit| {
        format!("`{}` cannot be applied to {} and {}", symbol(op), describe(a), describe(b))
    };
    match (&a, &b) {
        (Lit::Int(x), Lit::Int(y)) => {
            let (x, y) = (*x, *y);
            if let Some(result) = compare(op, x, y) {
                return Ok(Lit::Bool(result));
            }
            let value = match op {
                BinOp::Add => x.checked_add(y),
                BinOp::Sub => x.checked_sub(y),
                BinOp::Mul => x.checked_mul(y),
                BinOp::Div | BinOp::Rem if y == 0 => {
                    return Err("division by zero in a constant".into());
                }
                BinOp::Div => x.checked_div(y),
                BinOp::Rem => x.checked_rem(y),
                BinOp::BitAnd => Some(x & y),
                BinOp::BitOr => Some(x | y),
                BinOp::BitXor => Some(x ^ y),
                BinOp::Shl | BinOp::Shr if !(0..64).contains(&y) => {
                    return Err("shift amount out of range in a constant".into());
                }
                BinOp::Shl => x.checked_mul(1i128 << y),
                BinOp::Shr => Some(x >> y),
                _ => None,
            };
            value.map(Lit::Int).ok_or_else(overflow)
        }
        (Lit::Float(x), Lit::Float(y)) => {
            let (x, y) = (f64::from_bits(*x), f64::from_bits(*y));
            if let Some(result) = compare(op, x, y) {
                return Ok(Lit::Bool(result));
            }
            let value = match op {
                BinOp::Add => x + y,
                BinOp::Sub => x - y,
                BinOp::Mul => x * y,
                BinOp::Div => x / y,
                _ => return Err(unsupported(&a, &b)),
            };
            Ok(Lit::Float(value.to_bits()))
        }
        (Lit::Bool(x), Lit::Bool(y)) => Ok(Lit::Bool(match op {
            BinOp::Eq => x == y,
            BinOp::Ne | BinOp::BitXor => x != y,
            BinOp::BitAnd => *x && *y,
            BinOp::BitOr => *x || *y,
            _ => return Err(unsupported(&a, &b)),
        })),
        (Lit::Char(x), Lit::Char(y)) => {
            compare(op, x, y).map(Lit::Bool).ok_or_else(|| unsupported(&a, &b))
        }
        (Lit::Str(x), Lit::Str(y)) => match op {
            BinOp::Eq => Ok(Lit::Bool(x == y)),
            BinOp::Ne => Ok(Lit::Bool(x != y)),
            _ => Err(unsupported(&a, &b)),
        },
        _ => Err(unsupported(&a, &b)),
    }
}

fn cast(value: Lit, to: &TypeRef) -> Result<Lit, String> {
    let target = match to {
        TypeRef::Path { segments, args, .. } if segments.len() == 1 && args.is_empty() => {
            primitive_type(&segments[0])
        }
        _ => None,
    };
    let unsupported =
        |value: &Lit| format!("{} cannot be cast to this type in a constant", describe(value));
    match (target, &value) {
        (Some(Ty::Int(int)), Lit::Int(v)) => Ok(Lit::Int(wrap(*v, int))),
        (Some(Ty::Int(int)), Lit::Float(bits)) => {
            // like `as` at run time: towards zero, and out-of-range values clamp
            let (min, max) = int.range();
            let v = f64::from_bits(*bits);
            let whole = if v.is_nan() { 0 } else { v as i128 };
            Ok(Lit::Int(whole.clamp(min, max)))
        }
        (Some(Ty::Int(_)), Lit::Bool(b)) => Ok(Lit::Int(*b as i128)),
        (Some(Ty::Int(int)), Lit::Char(c)) => Ok(Lit::Int(wrap(*c as i128, int))),
        (Some(Ty::Float(float)), Lit::Int(v)) => Ok(Lit::Float(round(*v as f64, float).to_bits())),
        (Some(Ty::Float(float)), Lit::Float(bits)) => {
            Ok(Lit::Float(round(f64::from_bits(*bits), float).to_bits()))
        }
        (Some(Ty::Char), Lit::Int(v)) if (0..=255).contains(v) => Ok(Lit::Char(*v as u8 as char)),
        (Some(Ty::Bool), Lit::Bool(_))
        | (Some(Ty::Char), Lit::Char(_))
        | (Some(Ty::Str), Lit::Str(_)) => Ok(value),
        _ => Err(unsupported(&value)),
    }
}

fn round(value: f64, float: FloatTy) -> f64 {
    match float {
        FloatTy::F32 => value as f32 as f64,
        FloatTy::F64 => value,
    }
}

/// The value of a constant expression. `lookup` gives the value of another constant.
pub fn eval(
    expr: &ConstExpr,
    lookup: &mut dyn FnMut(&[String]) -> Result<Lit, String>,
) -> Result<Lit, String> {
    eval_typed(expr, None, lookup)
}

/// The value of a constant expression, optionally knowing the expected integer type
/// (used for width-aware bitwise `!`).
pub fn eval_typed(
    expr: &ConstExpr,
    expected_int: Option<IntTy>,
    lookup: &mut dyn FnMut(&[String]) -> Result<Lit, String>,
) -> Result<Lit, String> {
    eval_with(expr, expected_int, lookup, &mut |_, _| {
        Err("`size_of` and `align_of` require a concrete type layout".into())
    })
}

/// The value of a constant expression, with hooks for constant lookup and `size_of`/`align_of`.
pub fn eval_with(
    expr: &ConstExpr,
    expected_int: Option<IntTy>,
    lookup: &mut dyn FnMut(&[String]) -> Result<Lit, String>,
    layout_of: &mut dyn FnMut(&TypeRef, bool) -> Result<u64, String>,
) -> Result<Lit, String> {
    match expr {
        ConstExpr::Lit(Lit::CStr(_) | Lit::Include { .. } | Lit::Unit) => Err("this is not a constant expression".into()),
        ConstExpr::Lit(lit) => Ok(lit.clone()),
        ConstExpr::Path(path) => {
            if let [ty, name] = path.as_slice()
                && primitive_type(ty).is_some()
            {
                // a built-in type has its own constants, and those of the traits it implements
                return match primitive_const(ty, name) {
                    Some(c) => Ok(c.0),
                    None => lookup(path).map_err(|why| {
                        if why.starts_with("cannot find constant") {
                            format!("`{ty}` has no constant named `{name}`")
                        } else {
                            why
                        }
                    }),
                };
            }
            lookup(path)
        }
        // a call of a function is not worked out while compiling
        ConstExpr::Call { path, .. } if matches!(path.as_slice(), [name] if name == "include_str" || name == "include_bytes") => Err(format!(
            "`{}` is not worked out in a constant: include the file in a `static` instead",
            path[0]
        )),
        ConstExpr::Call { .. } => Err("a constant must be a constant expression: literals, other constants and operators".into()),
        ConstExpr::Struct { .. } | ConstExpr::Tuple(_) | ConstExpr::Array(_) | ConstExpr::Repeat(..) => {
            Err("this is a value of a struct, tuple or array, where a number, `bool`, `char` or `str` is wanted".into())
        }
        ConstExpr::Field(..) | ConstExpr::Index(..) => {
            Err("field access and indexing in a constant require an aggregate constant".into())
        }
        ConstExpr::SizeOf(ty) => Ok(Lit::Int(layout_of(ty, true)? as i128)),
        ConstExpr::AlignOf(ty) => Ok(Lit::Int(layout_of(ty, false)? as i128)),
        ConstExpr::If { cond, then_br, else_br } => match eval_with(cond, None, lookup, layout_of)? {
            Lit::Bool(true) => eval_with(then_br, expected_int, lookup, layout_of),
            Lit::Bool(false) => eval_with(else_br, expected_int, lookup, layout_of),
            other => Err(format!("`if` condition in a constant must be a `bool`, found {}", describe(&other))),
        },
        ConstExpr::Neg(inner) => match eval_with(inner, expected_int, lookup, layout_of)? {
            Lit::Int(v) => v.checked_neg().map(Lit::Int).ok_or_else(|| "this constant expression overflows".into()),
            Lit::Float(bits) => Ok(Lit::Float((-f64::from_bits(bits)).to_bits())),
            other => Err(format!("{} cannot be negated", describe(&other))),
        },
        ConstExpr::Not(inner) => match eval_with(inner, expected_int, lookup, layout_of)? {
            Lit::Bool(b) => Ok(Lit::Bool(!b)),
            Lit::Int(v) => Ok(Lit::Int(match expected_int {
                Some(int) => wrap(!v, int),
                None => !v,
            })),
            other => Err(format!("`!` cannot be applied to {} in a constant", describe(&other))),
        },
        ConstExpr::Binary(op, lhs, rhs) => {
            let (a, b) = (
                eval_with(lhs, expected_int, lookup, layout_of)?,
                eval_with(rhs, expected_int, lookup, layout_of)?,
            );
            binary(*op, a, b)
        }
        ConstExpr::Logic { and, lhs, rhs } => match eval_with(lhs, None, lookup, layout_of)? {
            Lit::Bool(false) if *and => Ok(Lit::Bool(false)),
            Lit::Bool(true) if !*and => Ok(Lit::Bool(true)),
            Lit::Bool(_) => match eval_with(rhs, None, lookup, layout_of)? {
                Lit::Bool(b) => Ok(Lit::Bool(b)),
                other => Err(format!("`&&` and `||` need `bool` operands, found {}", describe(&other))),
            },
            other => Err(format!("`&&` and `||` need `bool` operands, found {}", describe(&other))),
        },
        ConstExpr::Cast(inner, to) => {
            let cast_int = match to.as_ref() {
                TypeRef::Path { segments, args, .. } if segments.len() == 1 && args.is_empty() => {
                    match primitive_type(&segments[0]) {
                        Some(Ty::Int(int)) => Some(int),
                        _ => None,
                    }
                }
                _ => None,
            };
            cast(eval_with(inner, cast_int.or(expected_int), lookup, layout_of)?, to)
        }
    }
}

/// Whether `expr` needs full type layouts or aggregate constants to evaluate (so it should
/// run in `AggCx` once ADTs are known).
pub fn needs_agg_phase(expr: &ConstExpr) -> bool {
    match expr {
        ConstExpr::Lit(_) | ConstExpr::Path(_) => false,
        ConstExpr::Field(..)
        | ConstExpr::Index(..)
        | ConstExpr::SizeOf(_)
        | ConstExpr::AlignOf(_) => true,
        ConstExpr::Neg(e) | ConstExpr::Not(e) | ConstExpr::Cast(e, _) => needs_agg_phase(e),
        ConstExpr::Binary(_, a, b)
        | ConstExpr::Logic { lhs: a, rhs: b, .. }
        | ConstExpr::Repeat(a, b) => needs_agg_phase(a) || needs_agg_phase(b),
        ConstExpr::If { cond, then_br, else_br } => {
            needs_agg_phase(cond) || needs_agg_phase(then_br) || needs_agg_phase(else_br)
        }
        ConstExpr::Struct { fields, base, .. } => {
            fields.iter().any(|(_, e)| needs_agg_phase(e))
                || base.as_deref().is_some_and(needs_agg_phase)
        }
        ConstExpr::Call { args, .. } | ConstExpr::Tuple(args) | ConstExpr::Array(args) => {
            args.iter().any(needs_agg_phase)
        }
    }
}
