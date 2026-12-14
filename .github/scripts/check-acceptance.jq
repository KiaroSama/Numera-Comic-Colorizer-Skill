# Run with -s and --slurpfile manifest tests/fixtures/manifest.json.
def expected_ids:
  [range(1; 40) | "A" + (if . < 10 then "0" else "" end) + tostring];

def nonempty:
  type == "string" and test("\\S");

# Recompute the verdict from the adapter and both compositor runs. Selecting a
# GPU at startup does not prove that it produced either image.
def physical:
  .kind == "Hardware" and
  (.device_type == "IntegratedGpu" or .device_type == "DiscreteGpu") and
  (.backend == "Dx12" or .backend == "Vulkan") and
  .fallback_reason == null and .runs == ["gpu", "gpu"];

def measured:
  .parity as $p |
  ($p | type == "object" and has("fallback_reason") and
    (.adapter_name | nonempty) and (.backend | nonempty) and
    (.device_type | nonempty) and (.driver | type == "string") and
    (.kind == "Hardware" or .kind == "Software" or .kind == "CpuOnly") and
    (.fallback_reason == null or (.fallback_reason | nonempty)) and
    (.runs | type == "array" and length == 2 and all(.[]; nonempty))) and
  (.cases[26].evidence |
    contains("Rgba8 on " + $p.runs[0] + ",") and
    contains("Rgba16 on " + $p.runs[1] + ",") and
    contains($p.adapter_name + " (" + $p.device_type + "), backend " + $p.backend + ",")) and
  .physical_gpu == ($p | physical);

def expected_status($physical):
  if .id == "A22" then "pending_live_host"
  elif .id == "A27" and ($physical | not) then "pending_hardware"
  else "pass" end;

length == 1 and ($manifest | length) == 1 and
($manifest[0].schema_version == 1) and
(.[0] |
  has("live") and .live == null and
  (.physical_gpu | type == "boolean") and measured and
  (.cases | map(.id)) == expected_ids and
  (.cases | map({id, scenario, expected})) == $manifest[0].cases and
  (.physical_gpu as $physical |
    all(.cases[];
      (.scenario | nonempty) and (.expected | nonempty) and
      (.evidence | nonempty) and .status == expected_status($physical))) and
  (.counts == (reduce .cases[] as $case ({}; .[$case.status] += 1)))
)
