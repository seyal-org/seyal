# Convenience wrapper. Each product still builds alone (see README); nothing here is required.
# with-zig.sh changes into crates/seyal-core/, so commands are re-rooted at the repository.
ZIG := sh crates/seyal-core/scripts/with-zig.sh sh -c 'cd "$(CURDIR)" && exec "$$@"' _
# The production build selector is release. Unqualified local builds use dev.
CHANNEL ?= $(or $(SEYAL_CHANNEL),dev)
export SEYAL_CHANNEL := $(CHANNEL)
CHANNEL_APP := $(shell . scripts/macos-channel.sh && macos_channel "$(CHANNEL)" && printf 'target/%s' "$$app_file")
RUN_TARGET := $(or $(CARGO_TARGET_DIR),target)/run/$(CHANNEL)
# A source run may start from another Seyal pane or a shell with test overrides.
RUN_ENV := env -u SEYAL_SOCKET -u SEYAL_STATE_DIR -u SEYAL_CONFIG -u SEYAL_TOKEN \
	-u SEYAL_PANE -u SEYAL_SESSION -u SEYAL_PANE_TOKEN -u SEYAL_PANE_ROUTE \
	-u SEYAL_PANE_CHANNEL -u SEYAL_CLI

.DEFAULT_GOAL := help
.PHONY: help setup build run test test-full test-cross-uid load-runs fuzz audit soak soak-smoke coverage check docs-check site-blog-check site-e2e site-quality verify-release-docs bundle package install-cli stop clean-tools

help:
	@echo "make setup        install Zig 0.17.1 into .tools/ if the one on PATH is not exact"
	@echo "make build        release build of seyal-core and seyal-term"
	@echo "make run          start the selected channel (CHANNEL=dev, beta or release)"
	@echo "make test         fast tier: unit + light integration tests of both products (hermetic)"
	@echo "make test-full    full tier: every test binary of both products (hermetic)"
	@echo "make check        fmt (every source file) + clippy -D warnings (+ unreachable_pub on shipped code) + file-size + licences + script syntax + perf-harness selftest + core independence + dependency boundaries + service-only term build + supply-chain static checks (CI's non-test checks)"
	@echo "make docs-check  customer docs and website gate: release claims and examples, licences, audit, typecheck, lint, unit tests, production builds (root and /seyal), JS size, truth lint, SEO and agent-surface check, rendered link/anchor/structure check (needs Node 22+; website/README.md)"
	@echo "make site-blog-check  the same website checks with BLOG_ENABLED=1 (the blog is off by default): tests, build, SEO, truth lint, links"
	@echo "make site-e2e  website browser checks: CSP, keyboard, palette, axe, analytics variants (installs Chromium)"
	@echo "make site-quality  heavy website checks: Lighthouse gates, WebKit+Firefox smoke, visual regression in the pinned container (Docker)"
	@echo "make verify-release-docs  replay the customer quick start and release-specific doc checks against a downloaded release (RELEASE, APP, ZIP, SHA256; isolated state, no install; docs/engineering.md)"
	@echo "make test-cross-uid  ignored test: another OS user cannot reach the socket (needs a second user and passwordless sudo)"
	@echo "make load-runs flake finder: the whole suite N times under CPU hogs (RUNS=5 HOGS=4); prints the failing tests of each run"
	@echo "make audit        supply chain: advisories, licences, sources, secrets, workflows, unsafe, exceptions + negative fixtures (needs cargo-deny, cargo-audit, gitleaks, actionlint)"
	@echo "make fuzz         longer deterministic fuzz campaign (FUZZ_SEED, FUZZ_SCALE, FUZZ_ITERS; docs/fuzzing.md)"
	@echo "make soak         sustained-load scenarios, then the 10-minute leak soak (soak-smoke: scenarios only, ~60 s)"
	@echo "make coverage     line coverage per product (needs: cargo install cargo-llvm-cov)"
	@echo "make bundle       build $(CHANNEL_APP) (ad-hoc signed, macOS; CHANNEL=dev, beta or release)"
	@echo "make package      production per-product archives and Seyal.app.zip in dist/"
	@echo "make install-cli  symlink the selected channel command to the bundle's seyal-term in ~/.local/bin"
	@echo "make stop         stop the running service and all its shells (asks first)"
	@echo "make clean-tools  delete .tools/"

setup:
	@$(ZIG) zig version

build:
	@$(ZIG) cargo build --release --locked --workspace

ifeq ($(shell uname -s),Darwin)
run: bundle
	@$(RUN_ENV) open "$(CHANNEL_APP)"
STOP_EXE = $(CHANNEL_APP)/Contents/MacOS/seyal-term
else
run:
	@$(ZIG) cargo build --release --locked --workspace --target-dir "$(RUN_TARGET)"
	@$(RUN_ENV) "$(STOP_EXE)"
STOP_EXE = $(RUN_TARGET)/release/seyal-term
endif

test:
	@$(ZIG) scripts/test.sh fast
	@$(ZIG) scripts/test.sh --release --locked -p seyal-term --features latency-bench --bin seyal-latency-bench

test-full:
	@$(ZIG) scripts/test.sh full

test-cross-uid:
	@$(ZIG) scripts/test.sh --release --locked -p seyal-core --test cross_uid -- --ignored

check:
	@$(ZIG) sh -c 'cargo fmt --check && cargo clippy --release --locked --workspace --all-targets -- -D warnings && cargo clippy --release --locked --workspace --lib --bins -- -D unreachable_pub'
	@sh scripts/check-fmt-all.sh
	@sh scripts/check-file-size.sh
	@python3 -I scripts/licenses.py crates/seyal-protocol crates/seyal-client crates/seyal-browser crates/seyal-core crates/seyal-term
	@python3 -I scripts/perf-harness.py selftest
	@python3 -I scripts/agent-recorder.py selftest
	@python3 -I scripts/check-test-hygiene.py selftest >/dev/null && python3 -I scripts/check-test-hygiene.py
	@for f in scripts/*.sh crates/seyal-core/scripts/*.sh; do sh -n "$$f" || exit 1; done
	@$(ZIG) env LOCKED=1 sh scripts/check-independence.sh
	@$(ZIG) cargo clippy --release --locked -p seyal-term --no-default-features -- -D warnings
	@$(ZIG) cargo clippy --release --locked -p seyal-term --features latency-bench --all-targets -- -D warnings
	@$(ZIG) cargo clippy --release --locked -p seyal-term --features latency-bench --bins -- -D warnings -D unreachable_pub
	@python3 -I scripts/macos-main-report.py --self-test >/dev/null
	@python3 -I scripts/test-release-evidence.py
	@python3 -I scripts/supply-chain.py static
	@python3 -I scripts/check-ci-coverage.py --self-test >/dev/null && python3 -I scripts/check-ci-coverage.py
	@python3 -I scripts/check-standards-counts.py --self-test >/dev/null && python3 -I scripts/check-standards-counts.py
	@python3 -I scripts/check-network-inventory.py --self-test >/dev/null && python3 -I scripts/check-network-inventory.py

docs-check:
	@node scripts/check-site-links.mjs --self-test
	@python3 -I scripts/verify-release-quickstart.py --from-docs --self-test
	@python3 -I scripts/verify-release-quickstart.py --from-docs --docs-only
	@cd website && export NEXT_TELEMETRY_DISABLED=1 SITE_URL=$${SITE_URL:-https://example.org} && npm ci --no-audit --no-fund && npm run licenses:self-test && npm run licenses && npm run audit:prod && npm run typecheck && npm run lint && npm test && npm run build && npm run size && npm run truth-lint:self-test && npm run truth-lint && npm run check-seo && npm run security-txt:self-test && node ../scripts/check-site-links.mjs --dir out --base '' && BASE_PATH=/seyal npm run build && npm run check-seo && npm run truth-lint
	@node scripts/check-site-links.mjs website/out --base /seyal --lockfile website/package-lock.json

site-blog-check:
	@cd website && export NEXT_TELEMETRY_DISABLED=1 BLOG_ENABLED=1 SITE_URL=$${SITE_URL:-https://example.org} && npm ci --no-audit --no-fund && npm run render && npm test && npm run build && npm run truth-lint && npm run check-seo && node ../scripts/check-site-links.mjs --dir out --base '' && BASE_PATH=/seyal npm run build && npm run check-seo && node ../scripts/check-site-links.mjs --dir out --base /seyal

site-e2e:
	@cd website && export NEXT_TELEMETRY_DISABLED=1 SITE_URL=http://127.0.0.1:8768 && npm ci --no-audit --no-fund && npm run e2e:variants && OUT_DIR=out-plausible npm run size && npm run build && npx playwright install chromium && npm run e2e

site-quality:
	@cd website && export NEXT_TELEMETRY_DISABLED=1 SITE_URL=$${SITE_URL:-http://127.0.0.1:8768} && npm ci --no-audit --no-fund && npm run build && npm run lhci && npx playwright install webkit firefox && npm run e2e:browsers && npm run e2e:visual:docker

verify-release-docs:
	@test -n "$(RELEASE)" -a -n "$(APP)" || { echo 'usage: make verify-release-docs RELEASE=2026.12.16 APP=/path/Seyal.app [ZIP=archive.zip SHA256=hex]' >&2; exit 2; }
	@python3 -I scripts/verify-release-quickstart.py --release "$(RELEASE)" --app "$(APP)" $(if $(ZIP),--zip "$(ZIP)") $(if $(SHA256),--sha256 "$(SHA256)") $(VERIFY_FLAGS)

load-runs:
	@$(ZIG) sh scripts/load-runs.sh $(or $(RUNS),5) $(or $(HOGS),4)

audit:
	@python3 -I scripts/supply-chain.py all

fuzz:
	@$(ZIG) scripts/fuzz.sh

soak:
	@$(ZIG) scripts/soak.sh

soak-smoke:
	@$(ZIG) scripts/soak.sh --smoke

coverage:
	@$(ZIG) scripts/coverage.sh

bundle:
	@$(ZIG) sh scripts/bundle-mac.sh "$(CHANNEL_APP)"

package:
	@sh scripts/package.sh

install-cli:
	@sh scripts/install-cli.sh "$(CHANNEL_APP)"

stop:
	@printf 'Stop the $(CHANNEL) Seyal service and end ALL its shells? [y/N] '; read a; \
	case "$$a" in y|Y|yes) env -u SEYAL_SOCKET "$(STOP_EXE)" --ctl core.stop ;; *) echo cancelled ;; esac

clean-tools:
	rm -rf .tools
