# Shared golden-path targets (owned by the platform team; included by Makefile).
#
# Service Makefiles define: lint, test, package (zips into dist/) and smoke.
#   make check                      everything CI runs on a pull request, offline
#   make deploy ENVIRONMENT=preview STAGE=pr-12   (GitHub Actions, or APPROVE=yes locally)
#   make destroy ENVIRONMENT=preview STAGE=pr-12  (ephemeral stages only)
#   make bootstrap ENVIRONMENT=preview            (once per account, admin creds)

ENVIRONMENT ?= preview
STAGE       ?= $(ENVIRONMENT)
TERRAFORM   ?= terraform

ifneq ($(wildcard deploy/$(ENVIRONMENT).env),)
include deploy/$(ENVIRONMENT).env
endif
# deploy/<environment>.env carries Terraform inputs as TF_VAR_*.
export $(filter TF_VAR_%,$(.VARIABLES))
export AWS_REGION

STATE_BUCKET ?= $(SERVICE)-$(ENVIRONMENT)-tfstate-$(AWS_ACCOUNT_ID)
TF_APP       := infra/app
TF_STACKS    := infra/modules/function infra/bootstrap infra/app
TF_VARS       = -var=service=$(SERVICE) -var=environment=$(ENVIRONMENT) -var=stage=$(STAGE) \
                -var=aws_region=$(AWS_REGION) -var=aws_account_id=$(AWS_ACCOUNT_ID)

.PHONY: check tf-fmt tf-check tf-init plan deploy destroy outputs bootstrap approve-guard

check: lint test package tf-check

tf-fmt:
	$(TERRAFORM) fmt -recursive infra

tf-check:
	$(TERRAFORM) fmt -check -recursive infra
	@set -e; for stack in $(TF_STACKS); do \
	  echo "terraform: $$stack" >&2; \
	  $(TERRAFORM) -chdir=$$stack init -backend=false -input=false -no-color >/dev/null; \
	  $(TERRAFORM) -chdir=$$stack validate -no-color; \
	  $(TERRAFORM) -chdir=$$stack test -no-color; \
	done

approve-guard:
	@test -n "$(SERVICE)" -a -n "$(AWS_ACCOUNT_ID)" -a -n "$(AWS_REGION)" || { echo "deploy/$(ENVIRONMENT).env is missing SERVICE, AWS_ACCOUNT_ID or AWS_REGION" >&2; exit 2; }
	@if [ "$(GITHUB_ACTIONS)" != "true" ] && [ "$(APPROVE)" != "yes" ]; then echo "remote changes need GitHub Actions or APPROVE=yes" >&2; exit 3; fi

tf-init: approve-guard
	$(TERRAFORM) -chdir=$(TF_APP) init -input=false -reconfigure \
	  -backend-config=bucket=$(STATE_BUCKET) \
	  -backend-config=key=app/$(STAGE).tfstate \
	  -backend-config=region=$(AWS_REGION) \
	  -backend-config=encrypt=true \
	  -backend-config=use_lockfile=true

plan: tf-init
	$(TERRAFORM) -chdir=$(TF_APP) plan -input=false $(TF_VARS)

deploy: tf-init
	$(TERRAFORM) -chdir=$(TF_APP) apply -input=false -auto-approve $(TF_VARS)
	@$(MAKE) --no-print-directory outputs

outputs:
	@mkdir -p dist
	$(TERRAFORM) -chdir=$(TF_APP) output -json > dist/outputs.json
	@echo "wrote dist/outputs.json" >&2

destroy: tf-init
	@case "$(STAGE)" in pr-*) ;; *) if [ "$(ALLOW_DESTROY)" != "yes" ]; then echo "refusing to destroy $(STAGE); set ALLOW_DESTROY=yes for a long-lived stage" >&2; exit 3; fi;; esac
	$(TERRAFORM) -chdir=$(TF_APP) destroy -input=false -auto-approve $(TF_VARS)
	@case "$(STAGE)" in pr-*) aws s3 rm "s3://$(STATE_BUCKET)/app/$(STAGE).tfstate" --only-show-errors;; esac

bootstrap:
	@test "$(APPROVE)" = "yes" || { echo "bootstrap changes IAM in $(AWS_ACCOUNT_ID); rerun with APPROVE=yes" >&2; exit 3; }
	bash scripts/bootstrap.sh $(ENVIRONMENT)
