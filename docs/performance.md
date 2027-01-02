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

The CPU was faster for all three workloads in that earlier debug-profile run. These timings do not establish release-profile performance. Separate parity tests use an 8 KiB GPU budget to force tile boundaries and verify both RGBA8 and RGBA16 against the CPU reference on DX12 (`32.0.16.2124`) and Vulkan (`NVIDIA 621.24`) hardware on the RTX 4070 Ti. Forced OS driver reset and non-NVIDIA GPU vendors were not tested.

## v1.7.0 pure-Rust optimization results

Version 1.7.0 adds safe, zero-`unsafe` optimizations that preserve bit-exact output across all protected, editable, smooth-field, and QA checks:

- **sRGB lookup tables (`colorcore-rs/src/palette.rs`, `types.rs`, `metrics.rs`):** `LazyLock<[f32; 256]>` for `srgb_u8_to_linear` and a monotonic `LazyLock<[f32; 255]>` threshold table for `linear_to_srgb_u8` replace per-pixel `powf` calls on 8-bit images with bit-exact equality.
- **Smooth-field and QA caches (`colorcore-rs/src/field.rs`, `local_tone.rs`, `metrics.rs`):** div-free local-window BFS coordinates, cached region factor lookups, bucketed edge-band passes, shared `src_lum` reuse across `retain_source_shading` and `restore_local_shading`, and a two-row rolling `QaCell` cache avoid redundant per-neighbor and multi-window recomputation.
- **Zero-extra-RAM strip ink check & validated diffs (`colorcore-rs/src/compose.rs`):** explicit `(row, col)` strip loops reuse `out[j][0]` to cache strip luminance within the 48-byte-per-pixel scratch budget, skip neighbor ink lookups when a strip and its 1-row halos contain no ink, and reuse the initial mask validation for protected diff counting.
- **GPU tile buffer reuse (`colorizer-gpu/src/kernels.rs`):** cached `source`, `field`, `result`, and `staging` buffers plus a cached `BindGroup` upload tiles via `queue.write_buffer` instead of recreating two buffers, two error scopes, and a bind group per tile.
- **Vision fast paths (`colorizer-vision/src/classify.rs`, `detect.rs`, `regions.rs`):** direct 8-bit `DynamicImage` dispatch avoids full-page `to_rgba16()` allocation, dense `Vec` label tables replace per-pixel `BTreeMap` lookups, and a single reusable binary buffer with slice scans replaces three `GrayImage::from_fn` allocations.

Measured on Windows with an NVIDIA GeForce RTX 4070 Ti, DX12 (`32.0.16.2147`), Rust `1.101.0`, synthetic 1024×1536 RGBA8 manga page (debug profile, bit-exact FNV-1a parity across CPU/GPU and QA):

| Stage | Baseline (v1.6.1) | Optimized (v1.7.0) | Speedup |
| --- | ---: | ---: | ---: |
| `classify_page_image` | 186.15 ms | 86.49 ms | 2.15× |
| `detect_protection` (10,937 shapes) | 2,375.58 ms | 1,716.96 ms | 1.38× |
| `compose_page` (CPU) | 1,940.62 ms | 1,021.74 ms | 1.90× |
| `compose_page` (GPU, RTX 4070 Ti DX12) | 1,749.03 ms | 1,036.77 ms | 1.69× |
| `extract_smooth_field` | 16,541.24 ms | 5,684.71 ms | 2.91× |
| `check_spatial_correspondence` (QA) | 21,944.54 ms | 6,885.55–8,273.12 ms | 2.65–3.19× |
| **Total 6-stage pipeline** | **46,980 ms** | **19,790–20,570 ms** | **2.28–2.37×** |

Total optimized process CPU time was `17,859.4 ms` and peak working set was `335.6 MiB`. Baseline `v1.6.1` signed CLI `masks build` on a 2048×3072 page measured `2.67 s` wall time, `2.00 s` CPU, and `226.2 MiB` peak working set via Fast Anything `4.5.1`.
