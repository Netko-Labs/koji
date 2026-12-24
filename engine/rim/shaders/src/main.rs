//! `cargo run` in this folder: `shape.wgsl` as the SPIR-V in `shape.h`, which is what the engine is built with.

use naga::back::spv;
use naga::proc::{BoundsCheckPolicies, BoundsCheckPolicy};
use naga::valid::{Capabilities, ValidationFlags, Validator};

fn main() {
    let source = include_str!("../shape.wgsl");
    let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|error| {
        eprintln!("{}", error.emit_to_string(source));
        std::process::exit(1)
    });
    let info = Validator::new(ValidationFlags::all(), Capabilities::PUSH_CONSTANT)
        .validate(&module)
        .expect("a valid module");
    let trusted = BoundsCheckPolicy::Unchecked;
    let options = spv::Options {
        lang_version: (1, 3),
        flags: spv::WriterFlags::empty(),
        bounds_check_policies: BoundsCheckPolicies {
            index: trusted,
            buffer: trusted,
            image_load: trusted,
            binding_array: trusted,
        },
        zero_initialize_workgroup_memory: spv::ZeroInitializeWorkgroupMemoryMode::None,
        ..Default::default()
    };
    let words = spv::write_vec(&module, &info, &options, None).expect("SPIR-V");
    let mut text = String::from("// Made from shaders/shape.wgsl by `cargo run` in shaders/.\nstatic const uint32_t SHAPE_SPIRV[] = {\n");
    for line in words.chunks(10) {
        let line: Vec<String> = line.iter().map(|word| format!("0x{word:08x}")).collect();
        text += &format!("  {},\n", line.join(", "));
    }
    text += "};\n";
    std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/shape.h"), text).expect("shape.h");
}
