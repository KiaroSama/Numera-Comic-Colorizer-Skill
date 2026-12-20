# Compute device policy

For a CPU-only machine, pass `--device cpu` to both `doctor` and `compose` to skip GPU discovery. For composition, use `--device auto` unless the user requests a device. It prefers a supported hardware GPU through `wgpu` and records the actual backend and reason if CPU fallback is needed. A software adapter does not count as hardware GPU evidence. Use `--device gpu` to require hardware and report the error if it is unavailable or the workload cannot run there. Use `--device cpu` for an explicit CPU run or parity comparison.

`compose` and `guide project` each default to `--budget-mib 512` for managed buffers. Leave room for driver and codec overhead. Reserve page buffers before choosing strip and tile sizes. GPU setup and pipeline initialization are serialized. If unsupported operations, device loss, allocation failure, or measured incompatibility require CPU in `auto`, record the reason and run the same preservation and QA checks on the result. Do not report a GPU speedup without a comparable CPU measurement and matching output checks.

```powershell
$colorizerRoot = 'G:\Program Files\Numera Comic Colorizer Skill'
$colorizerExe = Join-Path $colorizerRoot 'bin\numera-comic-colorizer.exe'
$colorizerProject = 'G:\Comics\Chapter 01 Color\work\project.json'
& $colorizerExe doctor
& $colorizerExe compose --project $colorizerProject --device auto
```

Compute device selection applies to local composition. It does not select a host image tool or change that tool's capabilities.
