//! Debug information: DWARF that tells a debugger which line of which file each instruction
//! of a function comes from, so that lldb or gdb can stop at a line, step, and show a
//! backtrace with places in the source.
//!
//! One compile unit per object file, one subprogram per function, and a line program built
//! from the source locations Cranelift kept for each instruction. Each named local of a
//! function is a variable in its stack slot, found from the frame pointer, with a type that
//! says how its bytes are laid out: numbers, pointers, structs, tuples, arrays, `str` and
//! slices as an address and a length, enums as their tag and, laid over each other, their
//! variants. On ELF the sections are
//! linked into the program; on Mach-O they stay in the object file, which the linker's debug
//! map points the debugger to. Windows, whose debuggers read CodeView, gets none.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ebe_sema::scope::{AdtKind, Env};
use ebe_sema::ty::{FloatTy, Ty};
use gimli::write::{
    Address, AttributeValue, DwarfUnit, EndianVec, Expression, LineProgram, LineString, Range,
    RangeList, RelocateWriter, Relocation, RelocationTarget, Sections, Unit, UnitEntryId, Writer,
};

use crate::layout::{Layouts, TAG_SIZE, ptr_size};
use gimli::{Encoding, Format, LineEncoding, RunTimeEndian, SectionId};
use object::write::{Object, SymbolId};
use object::{BinaryFormat, RelocationEncoding, RelocationFlags, RelocationKind, SectionKind};

/// Where the files a program is made of are on disk, by the logical names the compiler gives
/// them: `src/main.ebe`, `core/vec.ebe`, `raylib/raylib.ebe`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct SourcePaths {
    /// The project's directory, which `src/...` is in.
    pub root: PathBuf,
    /// Where the core library's sources were written out.
    pub core: PathBuf,
    /// The directory of each dependency, by its name.
    pub deps: Vec<(String, PathBuf)>,
}

impl SourcePaths {
    /// The file a logical name stands for.
    pub fn resolve(&self, logical: &str) -> PathBuf {
        let (first, rest) = logical.split_once('/').unwrap_or((logical, ""));
        let base = match first {
            "core" => self.core.clone(),
            "src" => self.root.join("src"),
            name => match self.deps.iter().find(|(dep, _)| dep == name) {
                Some((_, dir)) => dir.join("src"),
                None => return self.root.join(logical),
            },
        };
        rest.split('/').filter(|part| !part.is_empty()).fold(base, |path, part| path.join(part))
    }

    /// The directory of the package a logical name is in. A unit's debug information names
    /// its package's directory as the one it was compiled in (its files are named in full),
    /// so that a package has the same objects in every project that has it in one place.
    pub fn package_dir(&self, logical: &str) -> &Path {
        match logical.split('/').next().unwrap_or_default() {
            "core" => &self.core,
            name => self
                .deps
                .iter()
                .find(|(dep, _)| dep == name)
                .map_or(&self.root, |(_, dir)| dir.as_path()),
        }
    }
}

/// Whether to write debug information: unless `EBE_DEBUG_INFO=0` says not to.
pub fn enabled() -> bool {
    std::env::var("EBE_DEBUG_INFO").map_or(true, |value| value != "0")
}

/// What the debug information says about one function.
pub struct FnLines {
    /// Its symbol in the object file.
    pub symbol: SymbolId,
    /// Its name as written, `area`, and its symbol's name.
    pub name: String,
    pub linkage_name: String,
    /// The file it is written in, and the line it starts on.
    pub file: PathBuf,
    pub line: u32,
    /// How many bytes of code it is.
    pub size: u64,
    /// Where each line's instructions start: (offset into the function, line), by offset.
    pub rows: Vec<(u32, u32)>,
    /// Its named locals, parameters first.
    pub locals: Vec<LocalVar>,
}

/// A named local of a function and where it lives.
pub struct LocalVar {
    pub name: String,
    pub ty: Ty,
    /// Its place in the frame, from the frame pointer.
    pub offset: i64,
    /// The line it is declared on.
    pub line: u32,
    /// A parameter, rather than a variable of the body.
    pub param: bool,
}

/// The DWARF number of the frame pointer register.
fn frame_register() -> u16 {
    if cfg!(target_arch = "aarch64") { 29 } else { 6 }
}

/// The types of the variables, each described once in a compile unit.
struct Types<'l, 'e> {
    layouts: &'l mut Layouts<'e>,
    env: &'e Env,
    root: UnitEntryId,
    seen: HashMap<Ty, Option<UnitEntryId>>,
}

impl Types<'_, '_> {
    fn name(&self, ty: &Ty) -> Vec<u8> {
        self.env.display(ty, &[]).into_bytes()
    }

    fn base(&mut self, unit: &mut Unit, ty: &Ty, size: u64, encoding: gimli::DwAte) -> UnitEntryId {
        let id = unit.add(self.root, gimli::DW_TAG_base_type);
        let name = self.name(ty);
        let entry = unit.get_mut(id);
        entry.set(gimli::DW_AT_name, AttributeValue::String(name));
        entry.set(gimli::DW_AT_byte_size, AttributeValue::Udata(size));
        entry.set(gimli::DW_AT_encoding, AttributeValue::Encoding(encoding));
        id
    }

    fn pointer(&mut self, unit: &mut Unit, to: Option<UnitEntryId>) -> UnitEntryId {
        let id = unit.add(self.root, gimli::DW_TAG_pointer_type);
        let entry = unit.get_mut(id);
        entry.set(gimli::DW_AT_byte_size, AttributeValue::Udata(ptr_size()));
        if let Some(to) = to {
            entry.set(gimli::DW_AT_type, AttributeValue::UnitRef(to));
        }
        id
    }

    fn structure(
        &mut self,
        unit: &mut Unit,
        parent: UnitEntryId,
        name: Vec<u8>,
        size: u64,
    ) -> UnitEntryId {
        let id = unit.add(parent, gimli::DW_TAG_structure_type);
        let entry = unit.get_mut(id);
        entry.set(gimli::DW_AT_name, AttributeValue::String(name));
        entry.set(gimli::DW_AT_byte_size, AttributeValue::Udata(size));
        id
    }

    fn member(
        &mut self,
        unit: &mut Unit,
        of: UnitEntryId,
        name: &str,
        ty: Option<UnitEntryId>,
        offset: u64,
    ) {
        let Some(ty) = ty else { return };
        let id = unit.add(of, gimli::DW_TAG_member);
        let entry = unit.get_mut(id);
        entry.set(gimli::DW_AT_name, AttributeValue::String(name.as_bytes().to_vec()));
        entry.set(gimli::DW_AT_type, AttributeValue::UnitRef(ty));
        entry.set(gimli::DW_AT_data_member_location, AttributeValue::Udata(offset));
    }

    /// The description of `ty`, or `None` for a type with nothing to show.
    fn of(&mut self, unit: &mut Unit, ty: &Ty) -> Option<UnitEntryId> {
        if let Some(found) = self.seen.get(ty) {
            return *found;
        }
        let layout = self.layouts.of(ty);
        let id = match ty {
            Ty::Int(int) => {
                let encoding =
                    if int.signed() { gimli::DW_ATE_signed } else { gimli::DW_ATE_unsigned };
                Some(self.base(unit, ty, layout.size, encoding))
            }
            Ty::Bool => Some(self.base(unit, ty, 1, gimli::DW_ATE_boolean)),
            Ty::Char => Some(self.base(unit, ty, 4, gimli::DW_ATE_UTF)),
            Ty::Float(FloatTy::F32) | Ty::Float(FloatTy::F64) => {
                Some(self.base(unit, ty, layout.size, gimli::DW_ATE_float))
            }
            _ if ty.is_fat_pointer() => {
                let id = self.structure(unit, self.root, self.name(ty), layout.size);
                let raw = self.pointer(unit, None);
                self.member(unit, id, "data", Some(raw), 0);
                self.member(unit, id, "vtable", Some(raw), ptr_size());
                Some(id)
            }
            Ty::Ref(inner, _) | Ty::Ptr(inner) => {
                // made before what it points at, which may point back to it
                let id = self.pointer(unit, None);
                self.seen.insert(ty.clone(), Some(id));
                if let Some(to) = self.of(unit, inner) {
                    unit.get_mut(id).set(gimli::DW_AT_type, AttributeValue::UnitRef(to));
                }
                Some(id)
            }
            Ty::FnPtr(..) => Some(self.pointer(unit, None)),
            Ty::Str | Ty::Slice(..) => {
                let id = self.structure(unit, self.root, self.name(ty), layout.size);
                self.seen.insert(ty.clone(), Some(id));
                let elem = match ty {
                    Ty::Slice(elem, _) => (**elem).clone(),
                    _ => Ty::U8,
                };
                let elem = self.of(unit, &elem);
                let ptr = self.pointer(unit, elem);
                self.member(unit, id, "ptr", Some(ptr), 0);
                let len = self.of(unit, &Ty::USIZE);
                self.member(unit, id, "len", len, ptr_size());
                Some(id)
            }
            Ty::Array(elem, n) => match self.of(unit, elem) {
                Some(elem) => {
                    let id = unit.add(self.root, gimli::DW_TAG_array_type);
                    unit.get_mut(id).set(gimli::DW_AT_type, AttributeValue::UnitRef(elem));
                    let range = unit.add(id, gimli::DW_TAG_subrange_type);
                    unit.get_mut(range).set(gimli::DW_AT_count, AttributeValue::Udata(*n));
                    Some(id)
                }
                None => None,
            },
            Ty::Adt(adt, targs) => self.adt(unit, ty, *adt, targs, layout.size),
            _ => None,
        };
        self.seen.insert(ty.clone(), id);
        id
    }

    fn adt(
        &mut self,
        unit: &mut Unit,
        ty: &Ty,
        adt: ebe_sema::ty::DefId,
        targs: &[Ty],
        size: u64,
    ) -> Option<UnitEntryId> {
        let def = self.env.adt(adt)?.clone();
        let offsets = self.layouts.adt(ty).offsets.clone();
        match &def.kind {
            AdtKind::Struct(fields) => {
                let id = self.structure(unit, self.root, self.name(ty), size);
                self.seen.insert(ty.clone(), Some(id));
                for (i, field) in fields.iter().enumerate() {
                    let field_ty = self.of(unit, &field.ty.subst(targs));
                    self.member(
                        unit,
                        id,
                        &field.name,
                        field_ty,
                        offsets[0].get(i).copied().unwrap_or(0),
                    );
                }
                Some(id)
            }
            AdtKind::Enum(variants)
                if variants.iter().all(|v| v.fields.is_empty()) && variants.len() > 1 =>
            {
                let id = unit.add(self.root, gimli::DW_TAG_enumeration_type);
                let name = self.name(ty);
                let entry = unit.get_mut(id);
                entry.set(gimli::DW_AT_name, AttributeValue::String(name));
                entry.set(gimli::DW_AT_byte_size, AttributeValue::Udata(TAG_SIZE));
                for (index, variant) in variants.iter().enumerate() {
                    let v = unit.add(id, gimli::DW_TAG_enumerator);
                    let entry = unit.get_mut(v);
                    entry.set(
                        gimli::DW_AT_name,
                        AttributeValue::String(variant.name.as_bytes().to_vec()),
                    );
                    entry.set(gimli::DW_AT_const_value, AttributeValue::Udata(index as u64));
                }
                Some(id)
            }
            AdtKind::Enum(variants) => {
                // the tag, and every variant laid over the others: the tag says which one
                let id = self.structure(unit, self.root, self.name(ty), size);
                self.seen.insert(ty.clone(), Some(id));
                if variants.len() > 1 {
                    let tag = self.of(unit, &Ty::Int(ebe_sema::ty::IntTy::U32));
                    self.member(unit, id, "tag", tag, 0);
                }
                for (index, variant) in variants.iter().enumerate() {
                    let mut name = self.name(ty);
                    name.extend_from_slice(format!("::{}", variant.name).as_bytes());
                    let inner = self.structure(unit, self.root, name, size);
                    for (i, field) in variant.fields.iter().enumerate() {
                        let field_ty = self.of(unit, &field.ty.subst(targs));
                        let offset =
                            offsets.get(index).and_then(|o| o.get(i)).copied().unwrap_or(0);
                        self.member(unit, inner, &field.name, field_ty, offset);
                    }
                    self.member(unit, id, &variant.name, Some(inner), 0);
                }
                Some(id)
            }
        }
    }
}

/// A section's bytes and the places in it that the linker or debugger fills in.
#[derive(Clone)]
struct DebugWriter {
    data: EndianVec<RunTimeEndian>,
    relocations: Vec<Relocation>,
}

impl RelocateWriter for DebugWriter {
    type Writer = EndianVec<RunTimeEndian>;

    fn writer(&self) -> &Self::Writer {
        &self.data
    }

    fn writer_mut(&mut self) -> &mut Self::Writer {
        &mut self.data
    }

    fn relocate(&mut self, relocation: Relocation) {
        self.relocations.push(relocation);
    }
}

/// Add the debug information of `fns` to `object`.
pub fn emit<'e>(
    object: &mut Object,
    root: &Path,
    unit_name: &str,
    fns: &[FnLines],
    layouts: &mut Layouts<'e>,
    env: &'e Env,
) -> Result<(), String> {
    let format = object.format();
    if !matches!(format, BinaryFormat::Elf | BinaryFormat::MachO) || fns.is_empty() {
        return Ok(());
    }
    let encoding = Encoding { format: Format::Dwarf32, version: 4, address_size: 8 };
    let mut dwarf = DwarfUnit::new(encoding);
    let text = |s: &str| s.as_bytes().to_vec();
    let working_dir = root.to_string_lossy().into_owned();
    let mut program = LineProgram::new(
        encoding,
        LineEncoding::default(),
        LineString::String(text(if working_dir.is_empty() { "." } else { &working_dir })),
        None,
        LineString::String(text(unit_name)),
        None,
    );
    let directory = program.default_directory();
    let mut files = HashMap::new();
    for f in fns {
        let path = f.file.to_string_lossy().into_owned();
        if path.is_empty() || path.contains('\0') {
            continue;
        }
        files
            .entry(f.file.clone())
            .or_insert_with(|| program.add_file(LineString::String(text(&path)), directory, None));
    }
    let mut ranges = Vec::new();
    for (index, f) in fns.iter().enumerate() {
        let Some(&file) = files.get(&f.file) else { continue };
        let start = Address::Symbol { symbol: index, addend: 0 };
        program.begin_sequence(Some(start));
        // the start of the function is on its first line, for a breakpoint on its name
        let mut rows = vec![(0u32, f.line.max(1))];
        rows.extend(
            f.rows.iter().copied().filter(|(offset, line)| *line > 0 && (*offset as u64) < f.size),
        );
        let mut last_line = 0;
        for (offset, line) in rows {
            if line == last_line {
                continue;
            }
            let row = program.row();
            row.address_offset = offset as u64;
            row.line = line as u64;
            row.file = file;
            program.generate_row();
            last_line = line;
        }
        program.end_sequence(f.size);
        ranges.push(Range::StartLength { begin: start, length: f.size });
    }
    dwarf.unit.line_program = program;
    let range_list = dwarf.unit.ranges.add(RangeList(ranges));

    let root_id = dwarf.unit.root();
    let unit_root = dwarf.unit.get_mut(root_id);
    unit_root.set(
        gimli::DW_AT_producer,
        AttributeValue::String(text(concat!("ebe ", env!("CARGO_PKG_VERSION")))),
    );
    unit_root.set(gimli::DW_AT_language, AttributeValue::Language(gimli::DW_LANG_C99));
    unit_root.set(gimli::DW_AT_name, AttributeValue::String(text(unit_name)));
    unit_root.set(
        gimli::DW_AT_comp_dir,
        AttributeValue::String(text(if working_dir.is_empty() { "." } else { &working_dir })),
    );
    unit_root.set(gimli::DW_AT_low_pc, AttributeValue::Address(Address::Constant(0)));
    unit_root.set(gimli::DW_AT_ranges, AttributeValue::RangeListRef(range_list));

    let mut types = Types { layouts, env, root: root_id, seen: HashMap::new() };
    for (index, f) in fns.iter().enumerate() {
        let Some(&file) = files.get(&f.file) else { continue };
        let id = dwarf.unit.add(root_id, gimli::DW_TAG_subprogram);
        let entry = dwarf.unit.get_mut(id);
        entry.set(gimli::DW_AT_name, AttributeValue::String(text(&f.name)));
        entry.set(gimli::DW_AT_linkage_name, AttributeValue::String(text(&f.linkage_name)));
        entry.set(gimli::DW_AT_external, AttributeValue::Flag(true));
        entry.set(
            gimli::DW_AT_low_pc,
            AttributeValue::Address(Address::Symbol { symbol: index, addend: 0 }),
        );
        entry.set(gimli::DW_AT_high_pc, AttributeValue::Udata(f.size));
        entry.set(gimli::DW_AT_decl_file, AttributeValue::FileIndex(Some(file)));
        entry.set(gimli::DW_AT_decl_line, AttributeValue::Udata(f.line as u64));
        let mut frame_base = Expression::new();
        frame_base.op_reg(gimli::Register(frame_register()));
        entry.set(gimli::DW_AT_frame_base, AttributeValue::Exprloc(frame_base));
        for local in &f.locals {
            let Some(ty) = types.of(&mut dwarf.unit, &local.ty) else { continue };
            let tag =
                if local.param { gimli::DW_TAG_formal_parameter } else { gimli::DW_TAG_variable };
            let var = dwarf.unit.add(id, tag);
            let entry = dwarf.unit.get_mut(var);
            entry.set(gimli::DW_AT_name, AttributeValue::String(text(&local.name)));
            entry.set(gimli::DW_AT_type, AttributeValue::UnitRef(ty));
            let mut location = Expression::new();
            location.op_fbreg(local.offset);
            entry.set(gimli::DW_AT_location, AttributeValue::Exprloc(location));
            entry.set(gimli::DW_AT_decl_file, AttributeValue::FileIndex(Some(file)));
            entry.set(gimli::DW_AT_decl_line, AttributeValue::Udata(local.line as u64));
        }
    }

    // every target the compiler writes objects for is little-endian
    let endian = RunTimeEndian::Little;
    let mut sections =
        Sections::new(DebugWriter { data: EndianVec::new(endian), relocations: Vec::new() });
    dwarf.write(&mut sections).map_err(|e| format!("cannot write debug information: {e}"))?;

    // every section first, so that a relocation can name any of them
    let segment = object.segment_name(object::write::StandardSegment::Debug).to_vec();
    let mut ids: HashMap<SectionId, object::write::SectionId> = HashMap::new();
    sections.for_each(|id, writer| -> Result<(), String> {
        if writer.data.len() == 0 {
            return Ok(());
        }
        let name = match format {
            // `.debug_info` is `__debug_info` in the `__DWARF` segment
            BinaryFormat::MachO => format!("__{}", &id.name()[1..]),
            _ => id.name().to_string(),
        };
        let section = object.add_section(segment.clone(), name.into_bytes(), SectionKind::Debug);
        ids.insert(id, section);
        Ok(())
    })?;
    let symbols: Vec<SymbolId> = fns.iter().map(|f| f.symbol).collect();
    sections.for_each(|id, writer| -> Result<(), String> {
        let Some(&section) = ids.get(&id) else { return Ok(()) };
        let mut data = writer.data.clone();
        let mut relocations = Vec::new();
        for reloc in &writer.relocations {
            match reloc.target {
                // Mach-O keeps the debug sections in the object file, unlinked: an offset
                // into another of them is simply written
                RelocationTarget::Section(_) if format == BinaryFormat::MachO => {
                    data.write_udata_at(reloc.offset, reloc.addend as u64, reloc.size)
                        .map_err(|e| format!("cannot write debug information: {e}"))?;
                }
                RelocationTarget::Section(target) => {
                    let Some(&target) = ids.get(&target) else { continue };
                    relocations.push((
                        reloc.offset,
                        object.section_symbol(target),
                        reloc.addend,
                        reloc.size,
                    ));
                }
                // against the function's section, at its offset: Mach-O then writes the
                // address the function has in the object file in place, which is where
                // a debugger reading the object file looks for it
                RelocationTarget::Symbol(index) => {
                    let (symbol, offset) = object
                        .symbol_section_and_offset(symbols[index])
                        .unwrap_or((symbols[index], 0));
                    relocations.push((
                        reloc.offset,
                        symbol,
                        reloc.addend + offset as i64,
                        reloc.size,
                    ));
                }
            }
        }
        object.set_section_data(section, data.into_vec(), 1);
        for (offset, symbol, addend, size) in relocations {
            object
                .add_relocation(
                    section,
                    object::write::Relocation {
                        offset: offset as u64,
                        symbol,
                        addend,
                        flags: RelocationFlags::Generic {
                            kind: RelocationKind::Absolute,
                            encoding: RelocationEncoding::Generic,
                            size: size * 8,
                        },
                    },
                )
                .map_err(|e| format!("cannot write debug information: {e}"))?;
        }
        Ok(())
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_names_resolve_to_files() {
        let paths = SourcePaths {
            root: PathBuf::from("/p"),
            core: PathBuf::from("/p/.ebe/builds/x/core"),
            deps: vec![("raylib".to_string(), PathBuf::from("/v/raylib"))],
        };
        assert_eq!(paths.resolve("src/main.ebe"), PathBuf::from("/p/src/main.ebe"));
        assert_eq!(paths.resolve("src/a/b.ebe"), PathBuf::from("/p/src/a/b.ebe"));
        assert_eq!(paths.resolve("core/vec.ebe"), PathBuf::from("/p/.ebe/builds/x/core/vec.ebe"));
        assert_eq!(paths.resolve("raylib/raylib.ebe"), PathBuf::from("/v/raylib/src/raylib.ebe"));
        assert_eq!(paths.package_dir("raylib/raylib.ebe"), Path::new("/v/raylib"));
        assert_eq!(paths.package_dir("core/vec.ebe"), Path::new("/p/.ebe/builds/x/core"));
        assert_eq!(paths.package_dir("src/main.ebe"), Path::new("/p"));
    }
}
