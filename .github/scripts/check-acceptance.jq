# Run with -s and --slurpfile manifest tests/fixtures/manifest.json.
def expected_ids:
  [range(1; 40) | "A" + (if . < 10 then "0" else "" end) + tostring];

def nonempty:
  type == "string" and test("\\S");

def expected_status($physical):
  if .id == "A22" then "pending_live_host"
  elif .id == "A27" and ($physical | not) then "pending_hardware"
  else "pass" end;

length == 1 and ($manifest | length) == 1 and
($manifest[0].schema_version == 1) and
(.[0] |
  has("live") and .live == null and
  (.physical_gpu | type == "boolean") and
  (.cases | map(.id)) == expected_ids and
  (.cases | map({id, scenario, expected})) == $manifest[0].cases and
  (.physical_gpu as $physical |
    all(.cases[];
      (.scenario | nonempty) and (.expected | nonempty) and
      (.evidence | nonempty) and .status == expected_status($physical))) and
  (.counts == (reduce .cases[] as $case ({}; .[$case.status] += 1)))
)
