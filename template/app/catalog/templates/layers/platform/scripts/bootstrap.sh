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

if aws s3api head-bucket --bucket "$state_bucket" >/dev/null 2>&1; then
  "$terraform" -chdir="$stack" init -input=false -reconfigure "${backend[@]}"
  "$terraform" -chdir="$stack" apply -input=false "${vars[@]}"
  exit 0
fi

# First run: the bucket does not exist yet, so apply with local state, then
# migrate that state into the new bucket.
override="$stack/zz_local_backend_override.tf"
trap 'rm -f "$override"' EXIT
printf 'terraform {\n  backend "local" {}\n}\n' > "$override"
"$terraform" -chdir="$stack" init -input=false -reconfigure
"$terraform" -chdir="$stack" apply -input=false "${vars[@]}"
rm -f "$override"
"$terraform" -chdir="$stack" init -input=false -migrate-state -force-copy "${backend[@]}"
echo "bootstrap complete: state in s3://$state_bucket/bootstrap/terraform.tfstate" >&2
echo "the local copy in infra/bootstrap/terraform.tfstate is git-ignored; delete it once the S3 copy is verified" >&2
"$terraform" -chdir="$stack" output -json
