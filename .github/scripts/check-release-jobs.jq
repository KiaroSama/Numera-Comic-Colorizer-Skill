def names:
  if . == "ci" then [
    "Repository hygiene (pure Rust)", "Format, Clippy & Rustdoc",
    "Offline acceptance matrix (A01-A39)", "Schema, Manifest & Signing Integrity",
    "Rust workspace (linux-x64)", "Rust workspace (linux-arm64)",
    "Rust workspace (windows-x64)", "Rust workspace (windows-arm64)"
  ] elif . == "dependency-audit.yml" then [
    "RustSec vulnerability audit (cargo-audit)", "License & ban policy audit (cargo-deny)"
  ] elif . == "semgrep.yml" then ["Semgrep SAST (Rust & Workflows)"]
  elif . == "gitleaks.yml" then ["Gitleaks secret scan"]
  elif . == "coverage.yml" or . == "coverage-tag" then [
    "Measure Rust workspace line coverage", "Publish and enforce Rust workspace coverage",
    "Deploy the main coverage badge"
  ]
  else error("unknown release requirement") end;

def passed($expected):
  (.jobs | type == "array") and .total_count == ($expected | length)
  and ([.jobs[].name] | sort) == ($expected | sort)
  and all(.jobs[]; .status == "completed" and
    .conclusion == (if $mode == "coverage-tag" and .name == "Deploy the main coverage badge"
                    then "skipped" else "success" end));

if $mode == "selftest" then
  ("ci" | names) as $ci |
  {total_count: 8, jobs: [$ci[] | {name: ., status: "completed", conclusion: "success"}]} |
  passed($ci) and
  all((.jobs[0] = .jobs[1]), (.jobs[-1].name = "Rust workspace (macos)"),
      (.jobs[1].conclusion = "skipped"), (.jobs[2].status = "in_progress"),
      (.total_count = 9), (.jobs += [.jobs[0]]), (del(.jobs[0]));
      passed($ci) | not)
else passed($mode | names) end
