#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
"${PYTHON:-python3}" - "$@" <<'PY'
import copy
import json
from pathlib import Path
import sys

from jsonschema import Draft202012Validator, ValidationError
from referencing import Registry

root = Path.cwd()
schema_dir = root / "schemas"


def read_json(path):
    def unique_object(pairs):
        result = dict(pairs)
        if len(result) != len(pairs):
            raise ValueError(f"duplicate JSON key in {path}")
        return result
    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_object)


def local_refs(node):
    if isinstance(node, dict):
        for key, value in node.items():
            if key in ("$ref", "$dynamicRef") and not (
                isinstance(value, str) and value.startswith("#/")
            ):
                raise ValueError(f"nonlocal schema reference: {value}")
            local_refs(value)
    elif isinstance(node, list):
        for value in node:
            local_refs(value)


def check_mapping(pairs, schemas):
    expected = {f"examples/host-exchange/{name}.json" for name in (
        "request", "result", "outcome_unknown", "work/project", "work/host-capabilities", "palette", "style"
    )} | {"examples/character-references/materials.json"} | {
        f"examples/character-correspondence/{name}.json" for name in ("request", "result", "sources")
    }
    if set(pairs) != expected or not all(
        example.startswith("examples/") and name in schemas
        and (root / example).resolve().is_relative_to(root / "examples")
        and (root / example).is_file()
        for example, name in pairs.items()
    ):
        raise ValueError("unexpected public schema pair")


schemas = {path.name: read_json(path) for path in schema_dir.glob("*.schema.json")}
if len(schemas) != 13:
    raise ValueError("expected 13 public schemas")
for name, schema in schemas.items():
    if schema.get("$id") != name or schema.get("$schema") != "https://json-schema.org/draft/2020-12/schema":
        raise ValueError(f"schema identity mismatch: {name}")
    local_refs(schema)
    Draft202012Validator.check_schema(schema)

pairs = read_json(root / ".github/scripts/public-schema-pairs.json")
check_mapping(pairs, schemas)
validators = {name: Draft202012Validator(schema, registry=Registry()) for name, schema in schemas.items()}
for example, name in pairs.items():
    validators[name].validate(read_json(root / example))


def rejects(action, label):
    try:
        action()
    except (ValidationError, ValueError):
        return
    raise AssertionError(f"accepted invalid control: {label}")


if sys.argv[1:] == ["--self-test"]:
    project = read_json(root / "examples/host-exchange/work/project.json")
    project_validator = validators["project.schema.json"]
    page = project["pages"][0]
    page["rendered_rev"] = 0
    rejects(lambda: project_validator.validate(project), "zero render revision")
    page["rendered_rev"] = 1
    project_validator.validate(project)
    page.update(rendered_rev=None, review_rev=0)
    project_validator.validate(project)
    result = read_json(root / "examples/host-exchange/result.json")
    validator = validators["render-result.schema.json"]
    missing = copy.deepcopy(result)
    del missing["attempt_id"]
    rejects(lambda: validator.validate(missing), "missing required property")
    bad_enum = dict(result, outcome="anything")
    rejects(lambda: validator.validate(bad_enum), "invalid enum")
    rejects(lambda: check_mapping(dict(pairs, unexpected="render-job.schema.json"), schemas), "extra pair")
    rejects(lambda: local_refs({"properties": {"x": {"$ref": "https://example.invalid/schema"}}}), "remote reference")
elif sys.argv[1:]:
    raise ValueError("usage: check-public-schemas.sh [--self-test]")

print(f"Validated {len(schemas)} meta-schemas and {len(pairs)} example mappings")
PY
