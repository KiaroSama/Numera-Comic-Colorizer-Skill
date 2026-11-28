# Composition performance

The debug-profile harness in `rust/colorizer-gpu/benches/pipeline.rs` runs with `cargo test --locked -p colorizer-gpu -- --ignored --nocapture`. It times a 256×384 page, a 2048×3072 page, and four sequential 2048×3072 compositions. Timings include CPU conversion and canonical encoding. GPU timings also include upload, dispatch, and readback. Setup and adapter selection are outside the timed section.

The default GPU tile budget is 512 MiB (536,870,912 bytes). Each tile allocates two input buffers, an output buffer, and a readback buffer, at 16 bytes per pixel each. Binding, buffer, and dispatch limits can lower the effective cap. The GPU budget excludes host memory. The harness reports 52 bytes per pixel of host composition buffers, excluding the original image, masks, color layer, and allocator or driver overhead. This is buffer accounting, not measured process memory.

Measured on Windows with an NVIDIA GeForce RTX 4070 Ti, DX12, driver `32.0.16.2124`. Each entry is one debug-profile run.

| Workload | CPU | GPU | Host composition buffers |
| --- | ---: | ---: | ---: |
| 256×384, one page | 120.60 ms | 190.15 ms | 5,111,808 bytes |
| 2048×3072, one page | 9,430.76 ms | 10,966.05 ms | 327,155,712 bytes |
| 2048×3072, four pages sequentially | 44,926.54 ms | 50,699.44 ms | 327,155,712 bytes per page |

The CPU was faster for all three workloads in this debug-profile run. These timings do not establish release-profile performance. Separate parity tests use an 8 KiB GPU budget to force tile boundaries and verify both RGBA8 and RGBA16 against the CPU reference on DX12 (`32.0.16.2124`) and Vulkan (`NVIDIA 621.24`) hardware on the RTX 4070 Ti. Forced OS driver reset and non-NVIDIA GPU vendors were not tested.
