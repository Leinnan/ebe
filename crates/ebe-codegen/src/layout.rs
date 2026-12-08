//! Size, alignment and field offsets of concrete types.
//!
//! Structs use C layout (fields in declaration order). Enums are a `u32` tag followed by the
//! fields of the active variant, each variant laid out like a struct that starts with the tag.

use std::collections::HashMap;

use ebe_sema::scope::{AdtKind, Env};
use ebe_sema::ty::{FloatTy, Ty};

use crate::cabi::{Flat, Leaf};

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
    ebe_sema::target::pointer_bytes()
}

fn align_up(value: u64, align: u64) -> u64 {
    value.div_ceil(align) * align
}

pub struct Layouts<'a> {
    env: &'a Env,
    cache: HashMap<Ty, Layout>,
    adts: HashMap<Ty, AdtLayout>,
}

impl<'a> Layouts<'a> {
    pub fn new(env: &'a Env) -> Self {
        Layouts { env, cache: HashMap::new(), adts: HashMap::new() }
    }

    pub fn of(&mut self, ty: &Ty) -> Layout {
        // Fast-path every O(1) type without hashing or allocating a HashMap key.
        match ty {
            Ty::Int(i) => {
                let bytes = (i.bits() / 8) as u64;
                return Layout { size: bytes, align: bytes };
            }
            Ty::Float(FloatTy::F32) | Ty::Char => return Layout { size: 4, align: 4 },
            Ty::Float(FloatTy::F64) => return Layout { size: 8, align: 8 },
            Ty::Bool => return Layout { size: 1, align: 1 },
            Ty::Ref(inner, _) | Ty::Ptr(inner) => {
                let p = ptr_size();
                return if matches!(**inner, Ty::Dyn(_)) {
                    Layout { size: 2 * p, align: p }
                } else {
                    Layout { size: p, align: p }
                };
            }
            Ty::FnPtr(..) => {
                let p = ptr_size();
                return Layout { size: p, align: p };
            }
            Ty::Str | Ty::Slice(..) => {
                let p = ptr_size();
                return Layout { size: 2 * p, align: p };
            }
            Ty::Unit | Ty::Never | Ty::Error | Ty::Param(_) | Ty::Infer(_) | Ty::Proj(_) | Ty::Dyn(_) => {
                return Layout { size: 0, align: 1 };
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
        let empty = || EMPTY.get_or_init(|| AdtLayout {
            layout: Layout { size: 0, align: 1 },
            offsets: vec![Vec::new()],
        });
        if self.adts.contains_key(ty) {
            return &self.adts[ty];
        }
        let Ty::Adt(id, targs) = ty else {
            return empty();
        };
        let env = self.env;
        let Some(def) = env.adt(*id) else {
            return empty();
        };
        let place_fields = |this: &mut Self, start: u64, fields: &[ebe_sema::scope::FieldDef]| {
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
                AdtLayout { layout: Layout { size: align_up(end, align), align }, offsets: vec![offsets] }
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

    /// The scalars a value is made of, with their byte offsets, for passing it to C. `None`
    /// for types that have no C equivalent (enums, `str`, slices).
    pub fn flatten(&mut self, ty: &Ty) -> Option<Flat> {
        let layout = self.of(ty);
        let mut leaves = Vec::new();
        // Anything this large is passed in memory whatever it contains (the largest value
        // passed in registers is four doubles), so its contents do not matter.
        if layout.size <= 32 {
            self.leaves(ty, 0, &mut leaves)?;
        }
        Some(Flat { size: layout.size, align: layout.align, leaves })
    }

    fn leaves(&mut self, ty: &Ty, base: u64, out: &mut Vec<(u64, Leaf)>) -> Option<()> {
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
                let size = self.of(elem).size;
                for i in 0..*n {
                    self.leaves(elem, base + i * size, out)?;
                }
            }
            Ty::Adt(id, targs) => {
                let env = self.env;
                let AdtKind::Struct(fields) = &env.adt(*id)?.kind else { return None };
                let offsets = self.adt(ty).offsets.first().cloned()?;
                for (field, offset) in fields.iter().zip(offsets) {
                    self.leaves(&field.ty.subst(targs), base + offset, out)?;
                }
            }
            _ => return None,
        }
        Some(())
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
