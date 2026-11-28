@group(0) @binding(0) var<storage, read> source: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read> field: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> output: array<vec4<f32>>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i >= arrayLength(&output) { return; }
    let s = source[i];
    let f = field[i];
    output[i] = vec4<f32>(s.rgb * (vec3<f32>(1.0) - f.a * (vec3<f32>(1.0) - f.rgb)), s.a);
}
