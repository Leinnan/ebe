//! Constants as bytes: a typed `ConstValue` laid out the way the code generator lays out a
//! value of its type, so that compiled code can read it like any other value.
//!
//! The result is plain data for both back ends to write: bytes, and the places in them
//! where the address of something else belongs.

use ebe_mir::{ConstValue, Instance};
use ebe_sema::scope::{AdtKind, Env};
use ebe_sema::ty::Ty;

use crate::layout::{Layouts, TAG_SIZE, ptr_size};

/// What an address inside a constant points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// Another static, by its symbol.
    Static(String),
    Fn(Instance),
    /// Text that lives beside the constant.
    Bytes(Vec<u8>),
    /// The contents of an included file, by their hash.
    Included([u8; 32]),
    /// `Flat::blobs[index]`
    Blob(usize),
}

/// A run of read-only bytes. The eight bytes at each relocation are zero and receive the
/// address of the target when the program is linked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Blob {
    pub bytes: Vec<u8>,
    pub align: u64,
    pub relocs: Vec<(u64, Target)>,
}

/// A constant and the unnamed data it points at. A blob only refers to blobs before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Flat {
    pub root: Blob,
    pub blobs: Vec<Blob>,
}

struct Writer<'l, 'e> {
    layouts: &'l mut Layouts<'e>,
    env: &'e Env,
    blobs: Vec<Blob>,
}

fn mismatch(env: &Env, ty: &Ty, value: &ConstValue) -> String {
    let mut shown = format!("{value:?}");
    if shown.len() > 80 {
        shown.truncate(shown.char_indices().nth(80).map_or(shown.len(), |(i, _)| i));
        shown.push_str("..");
    }
    format!("internal error: a constant of type `{}` cannot be `{shown}`", env.display(ty, &[]))
}

fn put(out: &mut Blob, at: u64, size: u64, value: u128) {
    let bytes = value.to_le_bytes();
    out.bytes[at as usize..(at + size) as usize].copy_from_slice(&bytes[..size as usize]);
}

/// Leave room at `at` for the address of `target`. The linker only fills in addresses that
/// are aligned like pointers.
fn point(out: &mut Blob, at: u64, target: Target) -> Result<(), String> {
    if !at.is_multiple_of(ptr_size()) {
        return Err(format!(
            "internal error: an address at offset {at} of a constant is not aligned"
        ));
    }
    out.align = out.align.max(ptr_size());
    out.relocs.push((at, target));
    Ok(())
}

impl Writer<'_, '_> {
    /// `values` one after another, each a `ty`.
    fn array(&mut self, ty: &Ty, values: &[ConstValue]) -> Result<Blob, String> {
        let layout = self.layouts.of(ty);
        let mut blob = Blob {
            bytes: vec![0; (layout.size * values.len() as u64) as usize],
            align: layout.align.max(1),
            relocs: Vec::new(),
        };
        for (i, value) in values.iter().enumerate() {
            self.write(&mut blob, i as u64 * layout.size, ty, value)?;
        }
        Ok(blob)
    }

    fn write(
        &mut self,
        out: &mut Blob,
        at: u64,
        ty: &Ty,
        value: &ConstValue,
    ) -> Result<(), String> {
        let env = self.env;
        match (ty, value) {
            // the bytes are zero to begin with
            (_, ConstValue::Zeroed) => {}
            (Ty::Int(int), value) => {
                let number = match value {
                    ConstValue::Int(v) => *v as u128,
                    ConstValue::SizeOf(of) => self.layouts.of(of).size as u128,
                    ConstValue::AlignOf(of) => self.layouts.of(of).align as u128,
                    ConstValue::OffsetOf(of, variant, index) => {
                        let offsets = &self.layouts.adt(of).offsets;
                        let offset = offsets
                            .get(variant.unwrap_or(0) as usize)
                            .and_then(|fields| fields.get(*index as usize));
                        match offset {
                            Some(offset) => *offset as u128,
                            None => return Err(mismatch(env, ty, value)),
                        }
                    }
                    _ => return Err(mismatch(env, ty, value)),
                };
                put(out, at, (int.bits() / 8) as u64, number);
            }
            (Ty::Bool, ConstValue::Bool(v)) => put(out, at, 1, *v as u128),
            (Ty::Char, ConstValue::Int(v)) => put(out, at, 4, *v as u128),
            (Ty::Float(ebe_sema::ty::FloatTy::F64), ConstValue::Float(bits)) => {
                put(out, at, 8, *bits as u128)
            }
            (Ty::Float(ebe_sema::ty::FloatTy::F32), ConstValue::Float(bits)) => {
                put(out, at, 4, (f64::from_bits(*bits) as f32).to_bits() as u128)
            }
            (Ty::Unit, ConstValue::Struct(values)) if values.is_empty() => {}
            (Ty::Str | Ty::Slice(..), ConstValue::Include { hash, len }) => {
                point(out, at, Target::Included(*hash))?;
                put(out, at + ptr_size(), ptr_size(), *len as u128);
            }
            (Ty::Str, ConstValue::Str(text)) => {
                point(out, at, Target::Bytes(text.as_bytes().to_vec()))?;
                put(out, at + ptr_size(), ptr_size(), text.len() as u128);
            }
            (Ty::Slice(elem, _), ConstValue::Slice(values)) => {
                // an empty slice is a null pointer and no elements, as an empty `Vec` gives
                if !values.is_empty() {
                    let blob = self.array(elem, values)?;
                    self.blobs.push(blob);
                    point(out, at, Target::Blob(self.blobs.len() - 1))?;
                    put(out, at + ptr_size(), ptr_size(), values.len() as u128);
                }
            }
            // an array, written in place: the method table of a type
            (Ty::Array(elem, n), ConstValue::Slice(values)) if values.len() as u64 == *n => {
                let size = self.layouts.of(elem).size;
                for (i, value) in values.iter().enumerate() {
                    self.write(out, at + i as u64 * size, elem, value)?;
                }
            }
            (Ty::Adt(id, targs), ConstValue::Struct(values)) => {
                let fields = match env.adt(*id).map(|adt| &adt.kind) {
                    Some(AdtKind::Struct(fields)) if fields.len() == values.len() => fields,
                    _ => return Err(mismatch(env, ty, value)),
                };
                for (i, (field, value)) in fields.iter().zip(values).enumerate() {
                    let offset = self.layouts.field_offset(ty, None, i as u32);
                    self.write(out, at + offset, &field.ty.subst(targs), value)?;
                }
            }
            (Ty::Adt(id, targs), ConstValue::Variant(variant, values)) => {
                let fields = match env.adt(*id).map(|adt| &adt.kind) {
                    Some(AdtKind::Enum(variants)) => match variants.get(*variant as usize) {
                        Some(v) if v.fields.len() == values.len() => &v.fields,
                        _ => return Err(mismatch(env, ty, value)),
                    },
                    _ => return Err(mismatch(env, ty, value)),
                };
                put(out, at, TAG_SIZE, *variant as u128);
                for (i, (field, value)) in fields.iter().zip(values).enumerate() {
                    let offset = self.layouts.field_offset(ty, Some(*variant), i as u32);
                    self.write(out, at + offset, &field.ty.subst(targs), value)?;
                }
            }
            (Ty::Ref(..), ConstValue::TypeInfo(of)) => {
                point(out, at, Target::Static(Instance::TypeInfo(of.clone()).symbol(env)))?;
            }
            (Ty::Ref(..), ConstValue::SchemaInfo(of)) => {
                point(out, at, Target::Static(Instance::SchemaInfo(of.clone()).symbol(env)))?;
            }
            (Ty::Ref(..), ConstValue::ApiInfo(id)) => {
                point(out, at, Target::Static(Instance::ApiInfo(*id).symbol(env)))?;
            }
            (Ty::Ptr(_) | Ty::FnPtr(..), ConstValue::FnAddr(inst)) => {
                point(out, at, Target::Fn(inst.clone()))?;
            }
            (Ty::Ptr(_), ConstValue::Vtable(of, dynamic)) => {
                point(
                    out,
                    at,
                    Target::Static(Instance::Vtable(of.clone(), dynamic.clone()).symbol(env)),
                )?;
            }
            (Ty::Ptr(_), ConstValue::Null) => {}
            _ => return Err(mismatch(env, ty, value)),
        }
        Ok(())
    }
}

/// Lay out `value`, a constant of type `ty`.
pub(crate) fn flatten<'e>(
    layouts: &mut Layouts<'e>,
    env: &'e Env,
    ty: &Ty,
    value: &ConstValue,
) -> Result<Flat, String> {
    let mut writer = Writer { layouts, env, blobs: Vec::new() };
    let root = writer.array(ty, std::slice::from_ref(value))?;
    Ok(Flat { root, blobs: writer.blobs })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ebe_sema::ty::IntTy;

    fn flat(ty: &Ty, value: &ConstValue) -> Result<Flat, String> {
        let env = Env::default();
        flatten(&mut Layouts::new(&env), &env, ty, value)
    }

    fn slice(elem: Ty) -> Ty {
        Ty::Slice(Box::new(elem), false)
    }

    #[test]
    fn numbers_take_the_width_of_their_type() {
        let out = flat(&Ty::Int(IntTy::U16), &ConstValue::Int(0x1234)).unwrap();
        assert_eq!(out.root.bytes, [0x34, 0x12]);
        assert_eq!(out.root.align, 2);
        let out = flat(&Ty::Int(IntTy::I32), &ConstValue::Int(-2)).unwrap();
        assert_eq!(out.root.bytes, [0xfe, 0xff, 0xff, 0xff]);
        let out = flat(&Ty::USIZE, &ConstValue::SizeOf(Ty::Str)).unwrap();
        assert_eq!(out.root.bytes, [16, 0, 0, 0, 0, 0, 0, 0]);
        assert!(out.blobs.is_empty() && out.root.relocs.is_empty());
    }

    #[test]
    fn text_is_an_address_and_a_length() {
        let out = flat(&Ty::Str, &ConstValue::Str("héllo".into())).unwrap();
        assert_eq!(out.root.bytes, [0, 0, 0, 0, 0, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(out.root.relocs, [(0, Target::Bytes("héllo".as_bytes().to_vec()))]);
        assert_eq!(out.root.align, 8);
    }

    #[test]
    fn slices_put_their_elements_in_a_blob_of_their_own() {
        let words =
            ConstValue::Slice(vec![ConstValue::Str("a".into()), ConstValue::Str("bc".into())]);
        let out = flat(&slice(Ty::Str), &words).unwrap();
        assert_eq!(out.root.relocs, [(0, Target::Blob(0))]);
        assert_eq!(out.root.bytes[8], 2);
        assert_eq!(out.blobs.len(), 1);
        assert_eq!(out.blobs[0].bytes.len(), 32);
        assert_eq!(out.blobs[0].bytes[8], 1);
        assert_eq!(out.blobs[0].bytes[24], 2);
        assert_eq!(
            out.blobs[0].relocs,
            [(0, Target::Bytes(b"a".to_vec())), (16, Target::Bytes(b"bc".to_vec()))]
        );

        // a blob only refers to blobs before it
        let nested = ConstValue::Slice(vec![
            ConstValue::Slice(vec![ConstValue::Int(1), ConstValue::Int(2)]),
            ConstValue::Slice(Vec::new()),
            ConstValue::Slice(vec![ConstValue::Int(3)]),
        ]);
        let out = flat(&slice(slice(Ty::U8)), &nested).unwrap();
        assert_eq!(out.blobs.len(), 3);
        assert_eq!(out.blobs[0].bytes, [1, 2]);
        assert_eq!(out.blobs[0].align, 1);
        assert_eq!(out.blobs[1].bytes, [3]);
        assert_eq!(out.blobs[2].relocs, [(0, Target::Blob(0)), (32, Target::Blob(1))]);
        assert_eq!(out.blobs[2].bytes[16..32], [0; 16], "an empty slice is null and no elements");
        assert_eq!(out.root.relocs, [(0, Target::Blob(2))]);
    }

    #[test]
    fn addresses_of_functions_and_other_statics() {
        let info = Ty::reference(Ty::Unit, false);
        let out = flat(&info, &ConstValue::TypeInfo(Ty::Bool)).unwrap();
        let symbol = Instance::TypeInfo(Ty::Bool).symbol(&Env::default());
        assert!(symbol.starts_with("_Etype_"));
        assert_eq!(out.root.relocs, [(0, Target::Static(symbol))]);

        let raw = Ty::ptr(Ty::U8);
        let out = flat(&raw, &ConstValue::FnAddr(Instance::Main)).unwrap();
        assert_eq!(out.root.relocs, [(0, Target::Fn(Instance::Main))]);
        let out = flat(&raw, &ConstValue::Null).unwrap();
        assert_eq!(out.root.bytes, [0; 8]);
        assert!(out.root.relocs.is_empty());
    }

    #[test]
    fn a_value_of_the_wrong_shape_is_an_error() {
        for (ty, value) in [
            (Ty::Str, ConstValue::Int(1)),
            (Ty::Bool, ConstValue::Null),
            (Ty::USIZE, ConstValue::Str("x".into())),
            (Ty::USIZE, ConstValue::OffsetOf(Ty::Bool, None, 0)),
            (Ty::reference(Ty::Unit, false), ConstValue::Null),
            (slice(Ty::Bool), ConstValue::Slice(vec![ConstValue::Int(1)])),
        ] {
            let error = flat(&ty, &value).unwrap_err();
            assert!(error.starts_with("internal error: a constant of type"), "{error}");
        }
    }
}
