//! Size, alignment and field offsets of concrete types: `ebe_sema::layout`, and how a value
//! is taken apart for the C calling convention.

use ebe_sema::scope::{AdtKind, FieldDef};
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

/// What a development build fills the storage of a local with when its scope ends. The debug
/// allocator fills freed memory with the same byte, and a word of it is no address.
pub const DEAD_BYTE: u8 = 0xDD;

/// The parts of a value of `ty` that can hold a pointer, as offsets and sizes: what has to be
/// zeroed in a value that was moved out of, so that the leak check finds no pointer in it.
pub fn pointer_parts(layouts: &mut Layouts<'_>, ty: &Ty) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    add_pointer_parts(layouts, ty, 0, &mut out);
    out
}

fn add_pointer_parts(layouts: &mut Layouts<'_>, ty: &Ty, base: u64, out: &mut Vec<(u64, u64)>) {
    match ty {
        Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Unit | Ty::Never => {}
        // the address comes first in a fat pointer
        Ty::Str | Ty::Slice(..) | Ty::Ref(..) | Ty::Ptr(_) => out.push((base, ptr_size())),
        Ty::Adt(id, targs) => {
            let Some(adt) = layouts.env().adt(*id) else {
                return add_whole(layouts, ty, base, out);
            };
            let offsets = layouts.adt(ty).offsets.clone();
            // of an enum, what any of its variants may hold a pointer in
            let variants: Vec<&[FieldDef]> = match &adt.kind {
                AdtKind::Struct(fields) => vec![fields],
                AdtKind::Enum(variants) => variants.iter().map(|v| v.fields.as_slice()).collect(),
            };
            let start = out.len();
            for (fields, offsets) in variants.iter().zip(&offsets) {
                for (field, offset) in fields.iter().zip(offsets) {
                    add_pointer_parts(layouts, &field.ty.subst(targs), base + offset, out);
                }
            }
            if variants.len() > 1 {
                let mut parts = out.split_off(start);
                parts.sort_unstable();
                parts.dedup();
                out.append(&mut parts);
            }
        }
        _ => add_whole(layouts, ty, base, out),
    }
}

fn add_whole(layouts: &mut Layouts<'_>, ty: &Ty, base: u64, out: &mut Vec<(u64, u64)>) {
    let size = layouts.of(ty).size;
    if size > 0 {
        out.push((base, size));
    }
}
