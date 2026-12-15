#!/usr/bin/env bash
# Read the public release from a fresh runner without access to the signing environment.
set -Eeuo pipefail
export LC_ALL=C
log() {
    printf '%s [%s] %s\n' "$(date -u +'%Y-%m-%dT%H:%M:%SZ')" "$1" "$2" >&2
}
trap 'status=$?; log ERROR "Release verification stopped at line $LINENO (exit $status)."; exit "$status"' ERR

[[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]
test "$GITHUB_REF" = "refs/tags/$TAG"
test "$EXPECTED_SHA" = "$GITHUB_SHA"
test "$(git rev-parse HEAD)" = "$EXPECTED_SHA"
version=${TAG#v}
root=$PWD
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
log INFO "Checking the published asset inventory for $TAG at $EXPECTED_SHA."
platforms=(linux-x64 linux-arm64 windows-x64 windows-arm64)
plugins=(plugin-portable plugin-antigravity)
archives=()
assets=(PROVENANCE.json SHA256SUMS SHA256SUMS.sig publisher.json publisher-key.pem publisher-cert.pem)
for target in "${platforms[@]}" "${plugins[@]}"; do
    file="numera-comic-colorizer-$version-$target.zip"
    archives+=("$file")
    assets+=("$file" "$file.sha256" "$file.sig")
done
gh api "repos/$GITHUB_REPOSITORY/releases/tags/$TAG" > release.json
jq -e --arg tag "$TAG" '
    .tag_name == $tag and .draft == false and
    (.assets | length == 24 and all(.[]; .state == "uploaded" and .size > 0)) and
    ([.assets[].name] | sort) == ($ARGS.positional | sort)
' --args "${assets[@]}" < release.json > /dev/null
patterns=()
for file in "${assets[@]}"; do
    patterns+=(--pattern "$file")
done
mkdir assets
gh release download "$TAG" --repo "$GITHUB_REPOSITORY" --dir assets "${patterns[@]}"
cd assets
for file in "${assets[@]}"; do
    sum=$(sha256sum "$file" | cut -d ' ' -f1)
    jq -e --arg name "$file" --arg hash "sha256:$sum" --argjson size "$(stat -c %s "$file")" \
        'any(.assets[]; .name == $name and .digest == $hash and .size == $size)' ../release.json >/dev/null
done

log INFO "Verifying publisher identity and signed checksums against the tagged source."
pinned="$root/docs/signing/publisher.json"
cmp "$pinned" publisher.json
jq -er '.public_key_pem' "$pinned" > ../trusted-key.pem
jq -er '.certificate_pem' "$pinned" > ../trusted-cert.pem
cmp ../trusted-key.pem publisher-key.pem
cmp ../trusted-cert.pem publisher-cert.pem
openssl dgst -sha256 -verify ../trusted-key.pem -signature SHA256SUMS.sig SHA256SUMS
sha256sum "${archives[@]}" PROVENANCE.json publisher.json publisher-key.pem publisher-cert.pem > ../observed
cmp ../observed SHA256SUMS
jq -e --arg repo "$GITHUB_REPOSITORY" --arg tag "$TAG" --arg version "$version" \
    --arg sha "$EXPECTED_SHA" --arg ci "$CI_RUN_ID" --arg run "$GITHUB_RUN_ID" '
    .repository == $repo and .tag == $tag and .version == $version and
    .source_sha == $sha and .ci_run_id == $ci and .workflow_run_id == $run and
    .targets == ["linux-x64", "linux-arm64", "windows-x64", "windows-arm64"] and
    .plugins == ["plugin-portable", "plugin-antigravity"]
' PROVENANCE.json >/dev/null
printf 'version=%s\nsource_sha=%s\n' "$version" "$EXPECTED_SHA" > ../provenance
for file in "${archives[@]}"; do
    log INFO "Verifying $file against the publisher key, tag and GitHub workflow."
    sha256sum "$file" | cmp - "$file.sha256"
    openssl dgst -sha256 -verify ../trusted-key.pem -signature "$file.sig" "$file"
    unzip -tq "$file"
    unzip -p "$file" PROVENANCE.txt | cmp - ../provenance
    # GitHub can expose a release before its newly issued attestations are indexed.
    for attempt in 1 2 3; do
        if gh attestation verify "$file" --repo "$GITHUB_REPOSITORY" \
                --source-ref "$GITHUB_REF" --source-digest "$EXPECTED_SHA" \
                --signer-workflow "$GITHUB_REPOSITORY/.github/workflows/release.yml" \
                --deny-self-hosted-runners; then
            break
        fi
        if [[ "$attempt" == 3 ]]; then
            log ERROR "Could not verify the workflow attestation for $file."
            exit 1
        fi
        log WARNING "Attestation check for $file failed on attempt $attempt. Retrying."
        sleep $((attempt * 10))
    done
done
log INFO "Verified all 24 assets, six archive signatures and six GitHub attestations for $TAG."

log INFO "Installing the marketplace from the verified public plugin archive."
mkdir "$work/portable"
unzip -q "numera-comic-colorizer-$version-plugin-portable.zip" -d "$work/portable"
for manifest in .claude-plugin/plugin.json .claude-plugin/marketplace.json; do
    cmp "$root/$manifest" "$work/portable/$manifest"
done
bash "$root/.github/scripts/check-claude-marketplace.sh" "$work/portable"
