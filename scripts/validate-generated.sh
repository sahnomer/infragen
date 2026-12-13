#!/usr/bin/env bash
# Generates Terraform for every scenario variant (and the brownfield import fixture), then
# runs `terraform fmt -check` and `terraform init -backend=false && terraform validate` on
# every root module. Never touches AWS: no credentials, no plan, no apply.
#
#   scripts/validate-generated.sh                 # all variants
#   scripts/validate-generated.sh startup-low-budget regulated-pci
#   KEEP=1 scripts/validate-generated.sh          # keep the output directory
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
scenario="$here/scenarios/architecture/web-app-with-db/fixtures"
import_fixture="$here/examples/brownfield/aws.json"
out="$(mktemp -d "${TMPDIR:-/tmp}/infragen-validate.XXXXXX")"
[[ -n "${KEEP:-}" ]] || trap 'rm -rf "$out"' EXIT

command -v terraform >/dev/null || { echo "terraform not found on PATH" >&2; exit 1; }
export TF_PLUGIN_CACHE_DIR="${TF_PLUGIN_CACHE_DIR:-$HOME/.terraform.d/plugin-cache}"
mkdir -p "$TF_PLUGIN_CACHE_DIR"
export TF_IN_AUTOMATION=1 TF_INPUT=0

(cd "$here" && cargo build -q -p infragen-cli)
bin="$here/target/debug/infragen"

variants=("$@")
if [[ $# -eq 0 ]]; then
  variants=(startup-low-budget high-availability regulated-pci spiky-event-traffic team-runs-kubernetes contradictory-requirements)
fi

for v in "${variants[@]}"; do
  args=() # expanded as ${args[@]+...}: bash 3.2 treats empty arrays as unset under set -u
  # The contradictory variant is infeasible by design: generate refuses (exit 2) until a
  # trade-off is accepted. Check the refusal, then accept the smallest relaxation that fits.
  if [[ "$v" == contradictory-requirements ]]; then
    set +e
    "$bin" generate "$scenario/$v/requirements.yaml" --out "$out/refused" >/dev/null 2>&1
    code=$?
    set -e
    [[ $code -eq 2 ]] || { echo "FAIL $v: expected exit 2 for an infeasible plan, got $code" >&2; exit 1; }
    echo "ok   $v: generate refused the infeasible plan (exit 2)"
    args=(--accept-option availability-99.5+rto-15m)
  fi
  "$bin" generate "$scenario/$v/requirements.yaml" --out "$out/$v" --date 2026-01-01 ${args[@]+"${args[@]}"} >/dev/null
done

# The documented example exercises paths the scenarios do not (S3 bucket, scheduled batch on ECS).
"$bin" generate "$here/examples/infra.yaml" --out "$out/example" --date 2026-01-01 >/dev/null

if [[ -f "$import_fixture" ]]; then
  set +e
  "$bin" import --fixture "$import_fixture" --out "$out/brownfield" >/dev/null
  set -e
fi

echo "== terraform fmt -check"
terraform fmt -check -recursive "$out"

jobs="${JOBS:-1}"  # the AWS provider is large; parallel starts can time out its plugin handshake
echo "== terraform init -backend=false && terraform validate ($jobs in parallel)"
check() {
  local dir="$1" rel="${1#"$2"/}" log
  if ! log="$(terraform -chdir="$dir" init -backend=false -input=false -no-color 2>&1)"; then
    printf 'FAIL init     %s\n%s\n' "$rel" "$(echo "$log" | tail -20)"; return 1
  fi
  # Retry once when the provider plugin fails to start (handshake timeouts under heavy parallel load).
  if ! log="$(terraform -chdir="$dir" validate -no-color 2>&1)" \
    && ! { grep -q "Failed to load plugin schemas" <<<"$log" && log="$(terraform -chdir="$dir" validate -no-color 2>&1)"; }; then
    printf 'FAIL validate %s\n%s\n' "$rel" "$(echo "$log" | head -40)"; return 1
  fi
  echo "ok   $rel"
}
export -f check

roots="$(find "$out" -name '*.tf' -not -path '*/modules/*' -not -path '*/.terraform/*' -exec dirname {} \; | sort -u)"
count="$(echo "$roots" | wc -l | tr -d ' ')"
# Warm the provider/module caches serially so parallel inits do not race on TF_PLUGIN_CACHE_DIR.
first="$(echo "$roots" | head -1)"
terraform -chdir="$first" init -backend=false -input=false -no-color >/dev/null

set +e
echo "$roots" | xargs -P "$jobs" -I{} bash -c 'check "$1" "$2"' _ {} "$out" | tee "$out/validate.log"
set -e
failed="$(grep -c '^FAIL' "$out/validate.log" || true)"

echo "== $count root modules, $failed failed"
[[ -n "${KEEP:-}" ]] && echo "output kept in $out"
exit $(( failed > 0 ))
