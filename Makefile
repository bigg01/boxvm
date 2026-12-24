VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
BIN     := target/x86_64-unknown-linux-musl/release/boxvm
PREFIX  ?= $(HOME)/.local
# Set this to a registry your cluster can pull from, e.g. registry.example.com/boxvm:0.1.0
IMAGE   ?= localhost/boxvm:$(VERSION)
# The name in profiles/claude.toml, so that a local build is used without a download
AGENT_IMAGE ?= ghcr.io/bigg01/boxvm-agent:latest
export PROMPT
PYTHON  ?= python3
LISTEN  ?= 127.0.0.1:7777

.DEFAULT_GOAL := help
.PHONY: help build install uninstall serve check lint helm unit e2e test-k8s providers test-remote example ask test-sdk test-examples editors test-editors docs docs-serve image image-agent image-cloud image-browser push deploy clean

help: ## Show this help
	@awk -F ':.*## ' '/^[a-z0-9-]+:.*## / {printf "  %-12s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

build: ## Build the release binary
	cargo build --release

install: build ## Install to PREFIX/bin (default ~/.local)
	install -Dm755 $(BIN) $(DESTDIR)$(PREFIX)/bin/boxvm
	ln -sf boxvm $(DESTDIR)$(PREFIX)/bin/kubectl-boxvm # makes `kubectl boxvm` work

uninstall: ## Remove the installed binary; keeps sandboxes
	rm -f $(DESTDIR)$(PREFIX)/bin/boxvm $(DESTDIR)$(PREFIX)/bin/kubectl-boxvm

serve: build ## Start the web UI on LISTEN
	$(BIN) serve --listen $(LISTEN)

check: ## Run lint, unit, e2e, provider tests and docs in parallel
	@$(MAKE) --no-print-directory -j5 --output-sync=target lint unit e2e providers docs

lint: ## Run clippy, where warnings are errors, and check the syntax of the web page
	cargo clippy --tests -- -D warnings
	node --check web/app.js

helm: ## Check the Helm chart; needs helm and PyYAML
	tests/helm.sh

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

providers: build ## Test the cloud plugins against fake tools
	tests/remote.sh providers

test-remote: build ## Test remote machines with a nested VM; needs 3 GB of memory and xorriso
	tests/remote.sh

example: build ## Let Claude Code write and run a program in a sandbox; uses your account
	examples/claude-code/run.sh

ask: build ## Give Claude Code your own prompt: make ask PROMPT="..."
	@examples/claude-code/ask.sh "$$PROMPT"

editors: ## Build the plugins for VS Code and JetBrains into dist/; needs Node.js and JDK 21
	mkdir -p dist
	cd plugins/vscode && npm run --silent package -- --out "$(CURDIR)/dist/boxvm-vscode.vsix"
	cd plugins/jetbrains && ./gradlew --console=plain -q buildPlugin
	cp plugins/jetbrains/build/distributions/boxvm-jetbrains-*.zip dist/boxvm-jetbrains.zip

test-editors: export BOXVM_TEST_BIN = $(CURDIR)/$(BIN)
test-editors: ## Test the editor plugins; needs a built boxvm. In real editors: plugins/vscode/test/editor.sh
	cd plugins/vscode && npm test
	cd plugins/jetbrains && ./gradlew --console=plain -q test -Pboxvm="$(BOXVM_TEST_BIN)"

docs: ## Build the documentation into docs/book
	mdbook build docs

docs-serve: ## Serve the documentation and open it
	mdbook serve docs --open

image: ## Build the Kubernetes image as IMAGE
	podman build -f deploy/Containerfile -t $(IMAGE) .

image-agent: ## Build the image of the claude profile
	podman build -t $(AGENT_IMAGE) deploy/agent

CLOUD_TAG ?= latest
image-cloud: ## Build the images of the aws, azure, gcp and hetzner profiles
	for c in aws azure gcp hetzner; do podman build --target $$c -t ghcr.io/bigg01/boxvm-$$c:$(CLOUD_TAG) deploy/cloud || exit 1; done

BROWSER_IMAGE ?= ghcr.io/bigg01/boxvm-browser:latest
image-browser: ## Build the image of the browser profile
	podman build -t $(BROWSER_IMAGE) deploy/browser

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
