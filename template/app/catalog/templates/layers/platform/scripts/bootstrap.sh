#!/usr/bin/env bash
# One-time, per-account setup run by an operator with short-lived admin
# credentials for the target account. Creates the KMS-encrypted state bucket,
# the workload permissions boundary and the GitHub OIDC deploy role, then moves
# this stack's own state into the bucket it created. Safe to rerun.
set -euo pipefail

environment="${1:?usage: scripts/bootstrap.sh preview|production}"
root="$(cd "$(dirname "$0")/.." && pwd)"
settings="$root/deploy/$environment.env"
stack="$root/infra/bootstrap"
terraform="${TERRAFORM:-terraform}"

[[ -f "$settings" ]] || { echo "missing $settings" >&2; exit 2; }
set -a
# shellcheck source=/dev/null
. "$settings"
set +a
: "${SERVICE:?}" "${AWS_ACCOUNT_ID:?}" "${AWS_REGION:?}" "${REPOSITORY:?}"
state_bucket="${STATE_BUCKET:-$SERVICE-$environment-tfstate-$AWS_ACCOUNT_ID}"

caller="$(aws sts get-caller-identity --query Account --output text)"
[[ "$caller" == "$AWS_ACCOUNT_ID" ]] || { echo "credentials are for $caller, settings expect $AWS_ACCOUNT_ID" >&2; exit 3; }

vars=(
  -var "service=$SERVICE"
  -var "environment=$environment"
  -var "aws_account_id=$AWS_ACCOUNT_ID"
  -var "aws_region=$AWS_REGION"
  -var "github_repository=$REPOSITORY"
  -var "create_github_oidc_provider=${CREATE_GITHUB_OIDC_PROVIDER:-false}"
)
backend=(
  -backend-config "bucket=$state_bucket"
  -backend-config "key=bootstrap/terraform.tfstate"
  -backend-config "region=$AWS_REGION"
  -backend-config "encrypt=true"
  -backend-config "use_lockfile=true"
)

# Show the plan, then apply exactly that plan. Running this script (via
# `make bootstrap APPROVE=yes`) is the operator's explicit approval.
converge() {
  local plan="$stack/bootstrap.tfplan"
  "$terraform" -chdir="$stack" plan -input=false -out="$plan" "${vars[@]}"
  "$terraform" -chdir="$stack" apply -input=false "$plan"
  rm -f "$plan"
}

state_key="bootstrap/terraform.tfstate"
local_state="$stack/terraform.tfstate"
bucket_exists=false
state_exists=false
if aws s3api head-bucket --bucket "$state_bucket" >/dev/null 2>&1; then
  bucket_exists=true
  if aws s3api head-object --bucket "$state_bucket" --key "$state_key" >/dev/null 2>&1; then
    state_exists=true
  fi
fi

if $state_exists; then
  if [[ -s "$local_state" ]]; then
    # A leftover from an earlier run would make `init` offer another migration.
    mv "$local_state" "$local_state.stale"
    echo "moved stale $local_state aside; the state of record is s3://$state_bucket/$state_key" >&2
  fi
  "$terraform" -chdir="$stack" init -input=false -reconfigure "${backend[@]}"
  converge
  exit 0
fi

if $bucket_exists && [[ ! -s "$local_state" ]]; then
  echo "s3://$state_bucket exists but holds no $state_key and there is no local state to migrate." >&2
  echo "Restore the state, or import the bootstrap resources, before rerunning." >&2
  exit 3
fi

# First run (or a run interrupted before migration): apply with local state --
# the bucket may not exist yet -- then migrate that state into the bucket.
override="$stack/zz_local_backend_override.tf"
trap 'rm -f "$override" "$stack/bootstrap.tfplan"' EXIT
printf 'terraform {\n  backend "local" {}\n}\n' > "$override"
"$terraform" -chdir="$stack" init -input=false -reconfigure
converge
rm -f "$override"
"$terraform" -chdir="$stack" init -input=false -migrate-state -force-copy "${backend[@]}"
aws s3api head-object --bucket "$state_bucket" --key "$state_key" >/dev/null
rm -f "$local_state" "$local_state.backup"
echo "bootstrap complete: state in s3://$state_bucket/$state_key" >&2
"$terraform" -chdir="$stack" output -json
