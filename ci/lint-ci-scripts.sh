#!/usr/bin/env bash

# This script runs linters for CI python scripts.
# It uses linters from PATH when present (e.g. the nix devShell), otherwise it
# installs the pinned versions from ci/pyproject.toml into a local venv.
#
# NOTE: Run from the project root; the venv is created under ci/.

set -euo pipefail # Safe, strict script execution

VENV_PATH=".venv"

function check_bin() {
  command -v "$1" >/dev/null
}

function check_and_load_venv() {
  # Prefer the tools already on PATH (e.g. provided by the nix devShell): those are
  # nix-built and run correctly on NixOS, unlike the dynamically-linked PyPI wheels.
  if check_bin ruff && check_bin pyrefly; then
    return
  fi

  [[ -d $VENV_PATH ]] || python3 -m venv -- $VENV_PATH
  source $VENV_PATH/bin/activate

  # The lint tools are pinned in ci/pyproject.toml
  pip install '.[lint]'
}

function main() {
  cd ci/

  check_and_load_venv

  echo
  echo ":: Running ruff linter..."
  ruff check

  echo
  echo ":: Running pyrefly type checker..."
  pyrefly check
}

main
