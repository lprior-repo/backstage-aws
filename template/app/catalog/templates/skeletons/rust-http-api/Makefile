# Service targets. Platform targets (check, deploy, destroy, bootstrap) come
# from platform.mk; Rust build targets come from rust.mk.
FUNCTIONS := api
.DEFAULT_GOAL := check

include rust.mk
include platform.mk

.PHONY: smoke
smoke:
	bash scripts/smoke.sh dist/outputs.json
