use std::{fs, path::Path};

#[test]
fn only_the_bundled_shader_reaches_the_gpu_parser() {
    let mut dirs = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    let mut loaders = 0;
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            if !path.extension().is_some_and(|ext| ext == "rs") {
                continue;
            }
            let source: String = fs::read_to_string(&path)
                .unwrap()
                .split_whitespace()
                .collect();
            let count = source.matches("create_shader_module").count();
            if count > 0 {
                assert_eq!(count, 1, "review every shader entry point in {path:?}");
                assert!(source.contains(concat!(
                    "device.create_shader_module(wgpu::ShaderModuleDescriptor{",
                    "label:Some(\"Colorcomposition\"),",
                    "source:wgpu::ShaderSource::Wgsl(include_str!(\"shaders/compose.wgsl\").into()),",
                    "})"
                )), "expected the compile-time composition shader in {path:?}");
                loaders += count;
            }
        }
    }
    assert_eq!(loaders, 1);
}
