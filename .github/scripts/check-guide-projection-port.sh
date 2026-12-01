#!/usr/bin/env bash
# Check the portable attenuation kernel against its numerical source on the hosted runner.
set -euo pipefail
repo=$(git rev-parse --show-toplevel)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
cd "$scratch"
asset=rust-anything-v5.1.0-x86_64-unknown-linux-gnu.tar.gz
curl --fail --location --silent --show-error --retry 3 --output "$asset" "https://github.com/erkamyaman/rust-anything/releases/download/v5.1.0/$asset"
printf '%s  %s\n' 4da065607c7f4b9e7783f5440261a0f2ddf1dd2c6efb607acb48dd000991f911 "$asset" | sha256sum --check --strict --status
tar -xzf "$asset"
tool=$(find "$scratch" -type f -name rust-anything -print -quit)
mkdir oracle
cat > oracle/sample.py <<'PY'
def attenuate(source: int, gray: int, weight: int) -> int:
    source = min(255, max(0, source))
    gray = min(255, max(0, gray))
    weight = min(255, max(0, weight))
    strength = min(1.0, max(0.0, (gray - 27.0) / 37.0))
    return round(source * (1.0 - min(0.86, weight / 255.0) * strength))
PY
"$tool" analyze oracle --lang python --json > analysis.json
"$tool" bridge oracle sample.py --out bridge --name attenuation --end-state replace
printf '\ncolorcore-rs = { path = "%s/rust/colorcore-rs" }\n' "$repo" > kernel-dependency
sed -i '/^\[dependencies\]/r kernel-dependency' bridge/Cargo.toml
cat > bridge/src/port.rs <<'RS'
//! The generated bridge calls the same attenuation implementation as the CLI.
pub fn attenuate(source: i64, gray: i64, weight: i64) -> Result<i64, String> {
    Ok(i64::from(colorcore_rs::guide_projection::attenuate_guide_sample(
        source.clamp(0, 255) as u16,
        gray.clamp(0, 255) as u8,
        weight.clamp(0, 255) as u8,
    )))
}
#[cfg(test)]
mod tests {
    use super::attenuate;

    #[test]
    fn original_ink_strength_and_saturation_limits() {
        assert_eq!(attenuate(240, 27, 255), Ok(240));
        assert_eq!(attenuate(240, 64, 255), Ok(34));
        assert_eq!(attenuate(160, 255, 1), Ok(159));
        assert_eq!(attenuate(80, 255, 0), Ok(80));
    }
}
RS
python3 - <<'PY' > samples.jsonl
import json
for source in (0, 1, 81, 127, 254, 255):
    for gray in (26, 27, 28, 32, 63, 64, 65, 255):
        for weight in (0, 1, 2, 63, 218, 219, 220, 255):
            print(json.dumps({"fn": "attenuate", "args": [source, gray, weight]}))
PY
"$tool" record bridge --inputs samples.jsonl
cargo fmt --manifest-path bridge/Cargo.toml
"$tool" build bridge
"$tool" diff bridge
"$tool" gate bridge
