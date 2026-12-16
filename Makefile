.PHONY: all fmt build check test docs servedocs cilint

# TODO drop before PR
export BUILD_OPTS = '--release'

all: build

test:
	cargo nextest run
	cargo nextest run -p wezterm-escape-parser # no_std by default

check:
	cargo check
	cargo check -p wezterm-escape-parser
	cargo check -p wezterm-cell
	cargo check -p wezterm-surface
	cargo check -p wezterm-ssh

build:
	cargo build $(BUILD_OPTS) -p wezterm
	cargo build $(BUILD_OPTS) -p wezterm-gui
	cargo build $(BUILD_OPTS) -p wezterm-mux-server
	cargo build $(BUILD_OPTS) -p strip-ansi-escapes

fmt:
	cargo +nightly fmt

docs:
	ci/make-docs.sh build

servedocs:
	ci/make-docs.sh serve

# Lint CI python scripts
cilint:
	ci/lint-ci-scripts.sh
