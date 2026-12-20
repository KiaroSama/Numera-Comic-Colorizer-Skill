# Composition performance

The debug-profile harness in `rust/colorizer-gpu/benches/pipeline.rs` runs with `cargo test --locked -p colorizer-gpu -- --ignored --nocapture`. It times a 256×384 page, a 2048×3072 page, and four sequential 2048×3072 compositions. Timings include CPU conversion and canonical encoding. GPU timings also include upload, dispatch, and readback. Setup and adapter selection are outside the timed section.

The CLI shares a 512 MiB default scratch budget between CPU strips and GPU tiles. In GPU and auto modes, strips reserve half the budget up to 32 MiB, leaving 480 MiB for GPU tiles at the default. CPU-only mode uses up to 32 MiB for strips. The kernel reuses output and readback buffers across dispatches and copies only the active tile. Each tile uses two input buffers, an output buffer, and a readback buffer, at 16 bytes per pixel each. Binding, buffer, and dispatch limits can lower the cap. The GPU budget excludes host memory.

CPU composition uses horizontal strips. `ComposeBudget` defaults to 32 MiB of working scratch for three linear RGBA buffers. A 4096 × 4096 RGBA8 page fits 170 rows per strip, using 33,423,360 bytes of scratch. The source, masks, color layer, and 67,108,864-byte final image are separate. These are planned buffer sizes, not measurements of total process memory.

`compose-v2` checks source contrast in overlapping 32-, 64-, and 128-pixel windows so a smooth color field cannot flatten local shading. The earlier timings below predate the strip implementation and do not measure its speed.

Measured on Windows with an NVIDIA GeForce RTX 4070 Ti, DX12, driver `32.0.16.2124`. Each entry is one debug-profile run.

| Workload | CPU | GPU | Historical host buffer estimate |
| --- | ---: | ---: | ---: |
| 256×384, one page | 120.60 ms | 190.15 ms | 5,111,808 bytes |
| 2048×3072, one page | 9,430.76 ms | 10,966.05 ms | 327,155,712 bytes |
| 2048×3072, four pages sequentially | 44,926.54 ms | 50,699.44 ms | 327,155,712 bytes per page |

The CPU was faster for all three workloads in this debug-profile run. These timings do not establish release-profile performance. Separate parity tests use an 8 KiB GPU budget to force tile boundaries and verify both RGBA8 and RGBA16 against the CPU reference on DX12 (`32.0.16.2124`) and Vulkan (`NVIDIA 621.24`) hardware on the RTX 4070 Ti. Forced OS driver reset and non-NVIDIA GPU vendors were not tested.
