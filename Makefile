VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
BIN     := target/x86_64-unknown-linux-musl/release/boxvm
PREFIX  ?= $(HOME)/.local
# Set this to a registry your cluster can pull from, e.g. registry.example.com/boxvm:0.1.0
IMAGE   ?= localhost/boxvm:$(VERSION)
export PROMPT
PYTHON  ?= python3
LISTEN  ?= 127.0.0.1:7777

.DEFAULT_GOAL := help
.PHONY: help build install uninstall serve check lint unit e2e test-k8s example ask test-sdk test-examples docs docs-serve image push deploy clean

help: ## Show this help
	@awk -F ':.*## ' '/^[a-z0-9-]+:.*## / {printf "  %-12s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

build: ## Build the release binary
	cargo build --release

install: build ## Install to PREFIX/bin (default ~/.local)
	install -Dm755 $(BIN) $(DESTDIR)$(PREFIX)/bin/boxvm

uninstall: ## Remove the installed binary; keeps sandboxes
	rm -f $(DESTDIR)$(PREFIX)/bin/boxvm

serve: build ## Start the web UI on LISTEN
	$(BIN) serve --listen $(LISTEN)

check: ## Run lint, unit, e2e and docs in parallel
	@$(MAKE) --no-print-directory -j4 --output-sync=target lint unit e2e docs

lint: ## Run clippy; warnings are errors
	cargo clippy --tests -- -D warnings

unit: ## Run unit tests
	cargo test

e2e: build ## Test real VMs; needs KVM, podman and internet access
	tests/e2e.sh

test-sdk: build ## Test both SDKs with real VMs; uses PYTHON
	@$(MAKE) --no-print-directory -j2 --output-sync=target test-sdk-python test-sdk-typescript

.PHONY: test-sdk-python test-sdk-typescript
test-sdk-python:
	cd sdk/python && PATH="$(CURDIR)/$(dir $(BIN)):$$PATH" $(PYTHON) -m unittest discover -s tests

test-sdk-typescript:
	cd sdk/typescript && npm install --no-audit --no-fund --silent && PATH="$(CURDIR)/$(dir $(BIN)):$$PATH" npm test

test-examples: build ## Run the examples in all languages
	PYTHON="$(PYTHON)" tests/examples.sh

test-k8s: build ## Test on the current kubectl context; installs into namespace boxvm
	BOXVM_RUNNER_IMAGE=localhost/boxvm:$(VERSION) tests/k8s.sh

example: build ## Let Claude Code write and run a program in a sandbox; uses your account
	examples/claude-code/run.sh

ask: build ## Give Claude Code your own prompt: make ask PROMPT="..."
	@examples/claude-code/ask.sh "$$PROMPT"

docs: ## Build the documentation into docs/book
	mdbook build docs

docs-serve: ## Serve the documentation and open it
	mdbook serve docs --open

image: ## Build the Kubernetes image as IMAGE
	podman build -f deploy/Containerfile -t $(IMAGE) .

push: image ## Build and push IMAGE
	podman push $(IMAGE)

deploy: ## Install the web UI on the current kubectl context, using IMAGE
	@echo "Deploying $(IMAGE) to context $$(kubectl config current-context)"
	kubectl get namespace boxvm >/dev/null 2>&1 || kubectl create namespace boxvm
	@kubectl -n boxvm get secret boxvm-web >/dev/null 2>&1 || \
	  kubectl -n boxvm create secret generic boxvm-web --from-literal=token=$$(openssl rand -hex 24)
	sed 's|localhost/boxvm:[0-9.]*|$(IMAGE)|' deploy/k8s.yaml | kubectl apply -f -

clean: ## Remove build output; keeps sandboxes
	cargo clean
	rm -rf docs/book
