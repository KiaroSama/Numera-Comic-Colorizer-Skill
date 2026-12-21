# Run with -s and --slurpfile manifest tests/fixtures/manifest.json.
def expected_ids:
  [range(1; 40) | "A" + (if . < 10 then "0" else "" end) + tostring];

def nonempty:
  type == "string" and test("\\S");

def bounded_text:
  nonempty and length <= 16384;

def report_shape:
  keys == ["cases", "counts", "live", "network", "parity", "physical_gpu"] and
  .network == "isolated_linux" and .live == null and
  (.physical_gpu | type == "boolean") and
  (.cases | map(.id)) == expected_ids and
  (.cases | map({id, scenario, expected})) == $manifest[0].cases and
  all(.cases[];
    keys == ["evidence", "expected", "id", "scenario", "status"] and
    (.evidence | bounded_text) and
    (.status == "pass" or .status == "fail" or .status == "not_exercised" or
      (.id == "A22" and .status == "pending_live_host") or
      (.id == "A27" and .status == "pending_hardware"))) and
  (.cases[35].evidence | contains("Hosted Linux execution was isolated from networking.")) and
  (.counts == (reduce .cases[] as $case ({}; .[$case.status] += 1))) and
  (if .parity == null then .physical_gpu == false
   else (.parity | keys == ["adapter_name", "backend", "device_type", "driver", "fallback_reason", "kind", "runs"] and
     (.adapter_name | bounded_text) and (.backend | bounded_text) and
     (.device_type | bounded_text) and (.driver | type == "string" and length <= 4096) and
     (.fallback_reason == null or (.fallback_reason | bounded_text)) and
     (.kind == "Hardware" or .kind == "Software" or .kind == "CpuOnly") and
     (.runs | length == 2 and all(.[]; . == "cpu" or . == "gpu"))) end);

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

def public_failure:
  "Offline check " + .id + " did not pass." +
  (if .id == "A36" then " Hosted Linux execution was isolated from networking." else "" end);

def unsuccessful: .status == "fail" or .status == "not_exercised";

def validated:
  length == 1 and ($manifest | length) == 1 and
  ($manifest[0].schema_version == 1) and (.[0] | report_shape);

if ($ARGS.named.mode // "gate") == "sanitize" then
  if validated then
    .[0] | (.cases[] | select(unsuccessful)) |= (.evidence = public_failure)
  else error("Invalid offline acceptance report") end
else
validated and
(.[0] |
  (if ($ARGS.named.mode // "gate") == "publish" then
     all(.cases[] | select(unsuccessful); .evidence == public_failure)
   else measured and
     (.cases[27].evidence | contains("Project journal") and contains("import before and after publication")
       and contains("merge refused and repeated publication") and contains("update before and after commit marker")
       and contains("Export refused before approval and preserved already promoted output")) and
     (.physical_gpu as $physical |
       all(.cases[]; .status == expected_status($physical))) end)
)
end
