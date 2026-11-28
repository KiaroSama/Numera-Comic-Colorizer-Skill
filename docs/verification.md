# Verification

## Verified workspace checks

The integrated workspace run on Windows 11 x64 with Rust `1.100.1` (`2026-11-28`) passed every local check on the locked dependency graph.

| Check | Command | Result |
| --- | --- | --- |
| Format | `cargo fmt --all --check` | Exit 0 |
| Lint | `cargo clippy --workspace --all-targets --locked -- -D warnings` | Exit 0, zero warnings |
| Tests | `cargo test --workspace --locked` | Exit 0: 77 passed, 0 failed, 1 ignored (opt-in debug timing harness) |
| Policy | `cargo deny check` | Exit 0: advisories, bans, licenses, and sources passed |
| Advisories | `cargo audit --no-fetch` | Exit 0: zero vulnerabilities |
| Static verify | `cargo run --locked -p xtask -- verify` | Exit 0: 5 manifests, 9 schemas, exchange pack, QA policy, signing metadata, 4-target graphs, 105 Rust files |
| Offline acceptance | `cargo run --locked -p xtask -- evaluate --offline` | Exit 0: 38 passing probes, 1 pending live host (`A22`) |
| Static security scan | `Semgrep 1.184.0` across 12 security-sensitive Rust files | Zero findings |

| Crate | Passed | Coverage note |
| --- | ---: | --- |
| `colorizer-ir` | 17/17 | Shared contracts, atomic journal, A08 provenance and thumbnail rejection |
| `colorcore-rs` | 6/6 | Linear-light composition, smooth-field checks, and property tests for protected-pixel preservation |
| `colorizer-gpu` | 2/2 | Parity suite passed in 1.10 s on an NVIDIA GeForce RTX 4070 Ti, DX12, driver `32.0.16.2124` (1 opt-in benchmark ignored by default) |
| `colorizer-vision` | 8/8 | Synthetic protection masks, reference crops, and correspondence checks |
| `colorizer-io` | 5/5 | Bounded image, archive, and PDF import, lossless PNG/CBZ/Flate-PDF export, and readback verification |
| `colorizer-host` | 10/10 | Offline exchange contract, A22 claimed digest and dimension checks, and real fixture hashes |
| `colorizer-review` | 9/9 | All 15 QA defect codes, review packs, artifact-bound ledger, and A37 scoped palette invalidation |
| `colorizer-install` | 8/8 | Transactional install, update, uninstall, rollback, and Revayat Comic coexistence |
| `numera-comic-colorizer-cli` | 9/9 | 2 unit tests plus 7 binary integration tests across import, workflow, export, resume, A22, A35, A36, and A37 |
| `xtask` | 3/3 | Packaging target mapping, verification checks, and offline acceptance harness |

The repository contains nine JSON schemas declaring Draft 2020-12, 15 QA defect codes, five plugin manifests, and one separate marketplace index.

The GPU parity fixture used an 8 KiB tile budget. CPU and GPU preserved protected samples exactly in RGBA8 and RGBA16. Editable samples differed by at most one least-significant bit. See [performance](performance.md) for the separate debug timing run.

## Pending: GitHub Actions and signing

- Record the exact commit SHA and run URLs for all four targets in [compatibility](compatibility.md) and for `Gitleaks / Gitleaks secret scan (push)`. A skipped scan does not pass.
- Record the published `v1.0.0` tag and the `numera-signing` release run. Verify the four shipped archives and `SHA256SUMS` against their detached signatures with `openssl dgst -sha256 -verify`.

## Pending: canonical executable and optional host sample

- Verify the signed `bin/numera-comic-colorizer.exe` extracted from the Windows x64 release archive and run `doctor --json` from that exact path.
- Run `cargo run --locked -p xtask -- evaluate --live-results <manifest>` with an optional live host sample and record the actual result without changing the offline Rust core.
