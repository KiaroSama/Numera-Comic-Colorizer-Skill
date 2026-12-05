# Replay a character correspondence packet

This repository-owned fixture has one 72 × 32 page with three editable flats separated by partially transparent ink, and one 18 × 6 nonuniform color sheet. The hand-authored proposal assigns Mira's winter coat to the left red patch, Ren's summer sleeve to the middle blue patch and Mira's spring coat to the right green patch. An unseen buckle stays unresolved. The flat shapes and colors exercise local contracts and make no claim about vision or live image generation.

From the extracted release root or a source checkout, run these commands in PowerShell 7. The example creates a fresh output directory. A source checkout can use a CLI installed on PATH. The CLI writes the oriented sheet, overlay, labels and detail crops during preparation. Compare the returned identifiers to the supplied result before importing it.

```powershell
$ErrorActionPreference = 'Stop'
$BinaryName = if ($IsWindows) { 'numera-comic-colorizer.exe' } else { 'numera-comic-colorizer' }
$PortableCli = Join-Path $PWD "bin/$BinaryName"
$Cli = if (Test-Path -LiteralPath $PortableCli -PathType Leaf) { $PortableCli } else { (Get-Command $BinaryName -CommandType Application -ErrorAction Stop).Source }
$Example = Join-Path $PWD 'examples/character-correspondence'
$Book = Join-Path ([System.IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
& $Cli import "$Example/page.png" --out $Book
if ($LASTEXITCODE -ne 0) { throw "import failed with exit code $LASTEXITCODE." }
& $Cli masks build --project $Book
if ($LASTEXITCODE -ne 0) { throw "masks build failed with exit code $LASTEXITCODE." }
Copy-Item "$Example/sheet.png" "$Book/work/references/sheet.png"
$Packet = & $Cli references correspondence-prepare --project $Book --sources "$Example/sources.json" --page p00001 --json | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw "references correspondence-prepare failed with exit code $LASTEXITCODE." }
$Result = Get-Content -Raw "$Example/result.json" | ConvertFrom-Json
if ($Packet.request_id -ne $Result.request_id -or $Packet.request_sha256 -ne $Result.request_sha256) { throw 'The current packet differs from the example.' }
& $Cli references correspondence-import --project $Book --proposal "$Example/result.json"
if ($LASTEXITCODE -ne 0) { throw "references correspondence-import failed with exit code $LASTEXITCODE." }
```

Inspect `mapping.json` beside the generated `request.json`, compare the proposed patches with the sheet, then publish the fixture's palette and inspect the rendered page.

```powershell
& $Cli palette lock --project $Book
if ($LASTEXITCODE -ne 0) { throw "palette lock failed with exit code $LASTEXITCODE." }
& $Cli masks hints --project $Book --page p00001
if ($LASTEXITCODE -ne 0) { throw "masks hints failed with exit code $LASTEXITCODE." }
& $Cli compose --project $Book --mode region-flat --device auto
if ($LASTEXITCODE -ne 0) { throw "compose failed with exit code $LASTEXITCODE." }
```

The Rust integration test also checks the immutable smooth-field host request against the same approved bindings and each attachment's actual file digest. Run it from the repository root:

```powershell
cargo test --locked -p numera-comic-colorizer-cli --test character_materials correspondence_example_binds_approved_hints_host_patches_and_native_pixels
if ($LASTEXITCODE -ne 0) { throw "fixture test failed with exit code $LASTEXITCODE." }
```

[sources.json](sources.json) declares whole work-relative originals. [request.json](request.json) is the actual CLI packet for this fixture. [result.json](result.json) is bound to that packet. Real artwork requires a freshly prepared request and a new visual proposal. [Reference instructions](../../skills/numera-comic-colorizer/references/reference-research.md#supplied-character-artwork)
