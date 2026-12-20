# Composition performance

The debug-profile harness in `rust/colorizer-gpu/benches/pipeline.rs` runs with `cargo test --locked -p colorizer-gpu -- --ignored --nocapture`. It times a 256×384 page, a 2048×3072 page, and four sequential 2048×3072 compositions. Timings include CPU conversion and canonical encoding. GPU timings also include upload, dispatch, and readback. Setup and adapter selection are outside the timed section.

Both `compose` and `guide project` default to `--budget-mib 512`. Each command checks planned buffers before it allocates them. Composition reserves space for metadata, regions, mask planes, source and proposal decoding, registration, the color field and output as each stage needs them. It writes PNG rows to a temporary file and publishes the file only after encoding succeeds. Projection counts both scans, the proposal, masks, processing buffers and the encoded output. If a stage cannot fit, increase the budget on a machine with enough free memory or use a smaller input.

This limit covers the buffers Numera manages. Allow extra memory for the allocator, codec internals, graphics driver and runtime. Other commands such as import and QA have their own limits.

For example, during flat composition a 4096 × 4096 RGBA8 page reserves 128 MiB for input and output, 96 MiB for masks and 240 MiB for the color layer. That leaves at most 48 MiB before metadata and region tables. CPU strips take up to 32 MiB at 48 bytes per pixel. With a GPU, the planner shares the remainder between strips and tiles. Each GPU pixel uses 64 bytes across two inputs, output and readback. Hardware limits can shrink tiles. If a complete row fits but even one GPU pixel would exceed the budget, `auto` can use CPU and record the reason. Explicit `gpu` fails. Smooth composition has additional intermediate fields and may need a larger budget for the same page.

`compose-v2` checks source contrast in overlapping 32-, 64-, and 128-pixel windows so a smooth color field cannot flatten local shading. The earlier timings below predate the strip implementation and do not measure its speed.

Measured on Windows with an NVIDIA GeForce RTX 4070 Ti, DX12, driver `32.0.16.2124`. Each entry is one debug-profile run.

| Workload | CPU | GPU | Historical host buffer estimate |
| --- | ---: | ---: | ---: |
| 256×384, one page | 120.60 ms | 190.15 ms | 5,111,808 bytes |
| 2048×3072, one page | 9,430.76 ms | 10,966.05 ms | 327,155,712 bytes |
| 2048×3072, four pages sequentially | 44,926.54 ms | 50,699.44 ms | 327,155,712 bytes per page |

The CPU was faster for all three workloads in this debug-profile run. These timings do not establish release-profile performance. Separate parity tests use an 8 KiB GPU budget to force tile boundaries and verify both RGBA8 and RGBA16 against the CPU reference on DX12 (`32.0.16.2124`) and Vulkan (`NVIDIA 621.24`) hardware on the RTX 4070 Ti. Forced OS driver reset and non-NVIDIA GPU vendors were not tested.
