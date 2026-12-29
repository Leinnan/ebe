//! The `.eh_frame` of Linux objects, which can go into shared libraries (a hot build's
//! patches, the library of `[lib]`).
//!
//! Cranelift writes the address of each function in its frame description as an absolute
//! pointer, which a shared library would have to fill in when it is loaded, in a section
//! that is read-only by then: the linker refuses. Written relative to where it is read
//! (`DW_EH_PE_pcrel | DW_EH_PE_sdata4`, as C compilers write it), it needs nothing at load.

use cranelift_codegen::isa::TargetIsa;
use cranelift_codegen::isa::unwind::systemv::UnwindInfo;
use gimli::write::{
    Address, EhFrame, EndianVec, FrameTable, RelocateWriter, Relocation, RelocationTarget,
};
use gimli::{RunTimeEndian, constants};
use object::write::{Object, StandardSection, SymbolId};
use object::{RelocationEncoding, RelocationFlags, RelocationKind};

/// A section's bytes and the places in it that the linker fills in.
struct Section {
    data: EndianVec<RunTimeEndian>,
    relocations: Vec<Relocation>,
}

impl RelocateWriter for Section {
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

/// Write the frame descriptions of `fns` (each function's symbol and how to unwind it).
pub(crate) fn write(
    object: &mut Object<'static>,
    isa: &dyn TargetIsa,
    fns: &[(SymbolId, UnwindInfo)],
) -> Result<(), String> {
    if fns.is_empty() {
        return Ok(());
    }
    let Some(mut cie) = isa.create_systemv_cie() else { return Ok(()) };
    cie.fde_address_encoding =
        constants::DwEhPe(constants::DW_EH_PE_pcrel.0 | constants::DW_EH_PE_sdata4.0);
    let mut table = FrameTable::default();
    let cie = table.add_cie(cie);
    for (index, (_, info)) in fns.iter().enumerate() {
        table.add_fde(cie, info.to_fde(Address::Symbol { symbol: index, addend: 0 }));
    }
    let endian = if isa.endianness() == cranelift_codegen::ir::Endianness::Little {
        RunTimeEndian::Little
    } else {
        RunTimeEndian::Big
    };
    let mut frames = EhFrame(Section { data: EndianVec::new(endian), relocations: Vec::new() });
    table.write_eh_frame(&mut frames).map_err(|e| format!("cannot write unwind tables: {e}"))?;
    let EhFrame(Section { data, relocations }) = frames;
    let section = object.section_id(StandardSection::EhFrame);
    object.append_section_data(section, &data.into_vec(), 8);
    for relocation in relocations {
        let RelocationTarget::Symbol(index) = relocation.target else { continue };
        let relative =
            relocation.eh_pe.is_some_and(|pe| pe.application() == constants::DW_EH_PE_pcrel);
        let flags = RelocationFlags::Generic {
            kind: if relative { RelocationKind::Relative } else { RelocationKind::Absolute },
            encoding: RelocationEncoding::Generic,
            size: if relative { 32 } else { relocation.size * 8 },
        };
        // against the function's section, at its offset: a local symbol, which a shared
        // library may refer to relative to itself, where the function's own name may be
        // replaced by another library's
        let (symbol, offset) =
            object.symbol_section_and_offset(fns[index].0).unwrap_or((fns[index].0, 0));
        object
            .add_relocation(
                section,
                object::write::Relocation {
                    offset: relocation.offset as u64,
                    symbol,
                    addend: relocation.addend + offset as i64,
                    flags,
                },
            )
            .map_err(|e| format!("cannot write unwind tables: {e}"))?;
    }
    Ok(())
}
