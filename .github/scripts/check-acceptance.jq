def expected_ids:
  [range(1; 40) | "A" + (if . < 10 then "0" else "" end) + tostring];

(.cases | map(.id)) == expected_ids and
all(.cases[];
  .status == "pass" or
  (.id == "A22" and .status == "pending_live_host") or
  (.id == "A27" and .status == "pending_hardware")
) and
(.counts.pass == ([.cases[] | select(.status == "pass")] | length))
