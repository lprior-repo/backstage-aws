#!/usr/bin/env bash
# Exercises a rendered golden-path repo against an AWS emulator (moto) with the
# real Makefile/Terraform/S3-backend flow -- no AWS account needed:
#   make bootstrap  -> state bucket, boundary, OIDC deploy role, state migration (and a rerun)
#   make deploy     -> approval guard, create, outputs
#   code update     -> redeploy with a changed artifact
#   make destroy    -> long-lived stage refused, PR stage destroyed, its state object removed
#   IAM coverage    -> every AWS API call Terraform made must be allowed by the deploy policy
#
# usage: test-aws-emulated.sh <rendered-repo> [artifact-dir-with-zips]
# needs: terraform, python3 (venv), curl, jq. Installs moto + awscli into a venv.
# Not covered (emulator limits): real IAM/boundary evaluation, API Gateway routing,
# S3 bucket-policy TLS rules (the bucket policy is dropped from the test copy).
set -euo pipefail

repo="$(cd "${1:?usage: $0 <rendered-repo> [artifact-dir]}" && pwd)"
artifacts="${2:-}"
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
port="${MOTO_PORT:-5055}"
endpoint="http://127.0.0.1:$port"
moto_pid=""
cleanup() { [[ -n "$moto_pid" ]] && kill "$moto_pid" 2>/dev/null || true; rm -rf "$work"; }
trap cleanup EXIT

step() { printf '\n### %s\n' "$*" >&2; }
fail() { printf 'FAIL: %s\n' "$*" >&2; exit 1; }

step "emulator"
python3 -m venv "$work/venv"
"$work/venv/bin/pip" install -q "moto[server]" awscli >&2
MOTO_IAM_LOAD_MANAGED_POLICIES=true "$work/venv/bin/moto_server" -H 127.0.0.1 -p "$port" >"$work/moto.log" 2>&1 &
moto_pid=$!
for _ in $(seq 1 30); do curl -s -o /dev/null "$endpoint/moto-api/" && break; sleep 1; done
curl -s -o /dev/null "$endpoint/moto-api/" || fail "moto did not start"

export PATH="$work/venv/bin:$PATH"
export AWS_ACCESS_KEY_ID=test AWS_SECRET_ACCESS_KEY=test AWS_DEFAULT_REGION=us-east-1
export AWS_ENDPOINT_URL_S3="$endpoint" AWS_ENDPOINT_URL_STS="$endpoint" AWS_ENDPOINT_URL_KMS="$endpoint" AWS_ENDPOINT_URL_IAM="$endpoint"
export CI='' GITHUB_ACTIONS=''

# A copy, never the original.
cp -R "$repo" "$work/repo"
cd "$work/repo"
rm -rf dist target infra/*/.terraform infra/modules/*/.terraform
sed -i "s/^AWS_ACCOUNT_ID=.*/AWS_ACCOUNT_ID=123456789012/; s/iam::[0-9]\{12\}:/iam::123456789012:/; s/tfstate-[0-9]\{12\}/tfstate-123456789012/" deploy/preview.env
sed "s#http://127.0.0.1:5055#$endpoint#g" "$here/moto_override.tf" > "$work/provider_override.tf"
cp "$work/provider_override.tf" infra/bootstrap/zz_moto_override.tf
cp "$work/provider_override.tf" infra/app/zz_moto_override.tf
# moto enforces the bucket policy's aws:SecureTransport deny and cannot speak TLS.
python3 - <<'PY'
import re
p = "infra/bootstrap/main.tf"
s = open(p).read()
a = s.index('resource "aws_s3_bucket_policy" "state"')
b = s.index("# --- Workload permissions boundary")
open(p, "w").write(s[:a] + s[b:])
PY

# moto serves path-style S3 only; the wrapper adds that to backend inits.
cat > "$work/terraform-wrapper" <<WRAP
#!/usr/bin/env bash
args=("\$@")
[[ " \$* " == *" -backend-config"* ]] && args+=("-backend-config=use_path_style=true")
exec terraform "\${args[@]}"
WRAP
chmod +x "$work/terraform-wrapper"
export TERRAFORM="$work/terraform-wrapper"

step "package"
mkdir -p dist
if [[ -n "$artifacts" ]]; then cp "$artifacts"/*.zip dist/; else make package >&2; fi
ls dist >&2

step "bootstrap (first run: local state, then migrate to S3)"
CREATE_GITHUB_OIDC_PROVIDER=true make bootstrap ENVIRONMENT=preview APPROVE=yes </dev/null >"$work/bootstrap1.log" 2>&1 || { tail -30 "$work/bootstrap1.log" >&2; fail "bootstrap"; }
aws s3api head-object --bucket http-api-preview-tfstate-123456789012 --key bootstrap/terraform.tfstate >/dev/null 2>&1 \
  || aws s3api head-object --bucket "$(sed -n 's/^STATE_BUCKET=//p' deploy/preview.env)" --key bootstrap/terraform.tfstate >/dev/null \
  || fail "bootstrap state was not migrated into S3"
[[ ! -s infra/bootstrap/terraform.tfstate ]] || fail "local bootstrap state should be removed after migration"

step "bootstrap again (must be idempotent, not prompt)"
CREATE_GITHUB_OIDC_PROVIDER=true make bootstrap ENVIRONMENT=preview APPROVE=yes </dev/null >"$work/bootstrap2.log" 2>&1 || { tail -30 "$work/bootstrap2.log" >&2; fail "bootstrap rerun"; }

step "deploy without approval is refused"
if make deploy ENVIRONMENT=preview STAGE=pr-9 </dev/null >/dev/null 2>&1; then fail "deploy ran without approval"; fi

export CI=true GITHUB_ACTIONS=true
step "deploy pr-9 (create)"
TF_LOG=DEBUG TF_LOG_PATH="$work/tf-1.log" make deploy ENVIRONMENT=preview STAGE=pr-9 </dev/null >"$work/deploy.log" 2>&1 || { tail -30 "$work/deploy.log" >&2; fail "deploy"; }
jq -e '.url.value | startswith("https://")' dist/outputs.json >/dev/null || fail "no url output"

step "deploy pr-9 (changed artifact)"
python3 - <<'PY'
import glob, os, zipfile
for path in glob.glob("dist/*.zip"):
    with zipfile.ZipFile(path, "w") as z:
        z.writestr("bootstrap", os.urandom(64) * 100)
PY
TF_LOG=DEBUG TF_LOG_PATH="$work/tf-2.log" make deploy ENVIRONMENT=preview STAGE=pr-9 </dev/null >"$work/deploy2.log" 2>&1 || { tail -30 "$work/deploy2.log" >&2; fail "redeploy"; }

step "destroy: long-lived stage refused; PR stage destroyed without an artifact"
if make destroy ENVIRONMENT=preview STAGE=preview </dev/null >/dev/null 2>&1; then fail "destroyed a long-lived stage without ALLOW_DESTROY"; fi
rm -rf dist
TF_LOG=DEBUG TF_LOG_PATH="$work/tf-3.log" make destroy ENVIRONMENT=preview STAGE=pr-9 </dev/null >"$work/destroy.log" 2>&1 || { tail -30 "$work/destroy.log" >&2; fail "destroy"; }
bucket="$(sed -n 's/^STATE_BUCKET=//p' deploy/preview.env)"
if aws s3api head-object --bucket "$bucket" --key app/pr-9.tfstate >/dev/null 2>&1; then fail "PR state object was not removed"; fi

step "IAM coverage of every API call"
cat "$work"/tf-1.log "$work"/tf-2.log "$work"/tf-3.log > "$work/tf-all.log"
for name in deploy-services deploy-state; do
  aws iam get-policy-version --policy-arn "arn:aws:iam::123456789012:policy/$(sed -n 's/^SERVICE=//p' deploy/preview.env)-preview-$name" \
    --version-id v1 --query PolicyVersion.Document --output json > "$work/$name.json"
done
python3 "$here/iam_coverage.py" "$work/tf-all.log" "$work/deploy-services.json" "$work/deploy-state.json" >&2

printf '\naws-emulated checks passed for %s\n' "$repo" >&2
