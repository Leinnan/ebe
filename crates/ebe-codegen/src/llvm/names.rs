//! The names of the functions of a Windows program, which nothing at run time would know
//! otherwise. Each function gets a record of the line table (see `crates/ebe-codegen/src/lines.rs`)
//! without a size and without lines: the runtime finds the start of a function in the unwind
//! tables, which LLVM writes, and looks the name up by it.

use inkwell::AddressSpace;
use inkwell::context::Context;
use inkwell::module::{Linkage, Module};
use inkwell::values::{BasicValue, FunctionValue};

pub(super) fn add_table<'cx>(cx: &'cx Context, module: &Module<'cx>) {
    let defined: Vec<FunctionValue> =
        std::iter::successors(module.get_first_function(), |f| f.get_next_function())
            .filter(|f| {
                f.count_basic_blocks() > 0 && f.get_linkage() != Linkage::AvailableExternally
            })
            .collect();
    let mut kept = Vec::new();
    for function in defined {
        let mut payload = crate::lines::name_prefix(&function.get_name().to_string_lossy());
        // no file name
        payload.push(0);
        let length = payload.len() as u32;
        payload.resize(payload.len().next_multiple_of(8), 0);
        let record = cx.const_struct(
            &[
                function.as_global_value().as_pointer_value().as_basic_value_enum(),
                cx.i32_type().const_zero().into(),
                cx.i32_type().const_int(length.into(), false).into(),
                cx.const_string(&payload, false).into(),
            ],
            true,
        );
        let global = module.add_global(record.get_type(), None, ".ebe.name");
        global.set_initializer(&record);
        global.set_constant(true);
        global.set_linkage(Linkage::Private);
        global.set_section(Some("ebelines"));
        global.set_alignment(8);
        kept.push(global.as_pointer_value());
    }
    if kept.is_empty() {
        return;
    }
    // nothing refers to a record
    let pointer = cx.ptr_type(AddressSpace::default());
    let used = module.add_global(pointer.array_type(kept.len() as u32), None, "llvm.compiler.used");
    used.set_initializer(&pointer.const_array(&kept));
    used.set_linkage(Linkage::Appending);
    used.set_section(Some("llvm.metadata"));
}
