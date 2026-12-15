//! Size, alignment and field offsets of concrete types: `ebe_sema::layout`, and how a value
//! is taken apart for the C calling convention.

use ebe_sema::scope::AdtKind;
use ebe_sema::ty::{FloatTy, Ty};

pub use ebe_sema::layout::{Layout, Layouts, TAG_SIZE, ptr_size};

use crate::cabi::{Flat, Leaf};

/// What the C calling convention needs to know of a type.
pub trait Flatten {
    /// The scalars a value is made of, with their byte offsets, for passing it to C. `None`
    /// for types that have no C equivalent (enums, `str`, slices).
    fn flatten(&mut self, ty: &Ty) -> Option<Flat>;
}

impl Flatten for Layouts<'_> {
    fn flatten(&mut self, ty: &Ty) -> Option<Flat> {
        let layout = self.of(ty);
        let mut leaves_out = Vec::new();
        // Anything this large is passed in memory whatever it contains (the largest value
        // passed in registers is four doubles), so its contents do not matter.
        if layout.size <= 32 {
            leaves(self, ty, 0, &mut leaves_out)?;
        }
        Some(Flat { size: layout.size, align: layout.align, leaves: leaves_out })
    }
}

fn leaves(layouts: &mut Layouts<'_>, ty: &Ty, base: u64, out: &mut Vec<(u64, Leaf)>) -> Option<()> {
    match ty {
        Ty::Int(i) => out.push((base, Leaf::Int((i.bits() / 8) as u8))),
        Ty::Bool => out.push((base, Leaf::Int(1))),
        Ty::Char => out.push((base, Leaf::Int(4))),
        // two words: C has no such pointer
        _ if ty.is_fat_pointer() => return None,
        Ty::Ref(..) | Ty::Ptr(_) | Ty::FnPtr(..) => out.push((base, Leaf::Int(ptr_size() as u8))),
        Ty::Float(FloatTy::F32) => out.push((base, Leaf::F32)),
        Ty::Float(FloatTy::F64) => out.push((base, Leaf::F64)),
        Ty::Array(elem, n) => {
            let size = layouts.of(elem).size;
            for i in 0..*n {
                leaves(layouts, elem, base + i * size, out)?;
            }
        }
        Ty::Adt(id, targs) => {
            let env = layouts.env();
            let AdtKind::Struct(fields) = &env.adt(*id)?.kind else { return None };
            let offsets = layouts.adt(ty).offsets.first().cloned()?;
            for (field, offset) in fields.iter().zip(offsets) {
                leaves(layouts, &field.ty.subst(targs), base + offset, out)?;
            }
        }
        _ => return None,
    }
    Some(())
}
