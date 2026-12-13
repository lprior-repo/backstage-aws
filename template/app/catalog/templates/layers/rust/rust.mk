# Shared Rust Lambda targets (platform-owned; included by Makefile).
# The service Makefile sets FUNCTIONS to its binary names.
CARGO        ?= cargo
LAMBDA_FLAGS ?= --release --locked --arm64 --output-format zip

.PHONY: lint test package fmt

fmt:
	$(CARGO) fmt --all

lint:
	$(CARGO) fmt --all -- --check
	$(CARGO) clippy --locked --all-targets -- -D warnings

test:
	$(CARGO) test --locked

package:
	@mkdir -p dist
	$(CARGO) lambda build $(LAMBDA_FLAGS) $(addprefix --bin ,$(FUNCTIONS))
	@for fn in $(FUNCTIONS); do cp "target/lambda/$$fn/bootstrap.zip" "dist/$$fn.zip"; echo "dist/$$fn.zip" >&2; done
