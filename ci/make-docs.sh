#!/usr/bin/env bash
# Build (or serve) the WezTerm documentation site with mkdocs.
# Handles lua-fence formatting and regeneration of files derived from release metadata.

# Print script usage and exit.
function usage_and_exit() {
  local exit_code="$1"
  cat <<'EOF'
Usage: ci/make-docs.sh [build|serve] [--lua-format check|fix|skip] [-- <mkdocs arguments>]

Build (or serve) the WezTerm documentation site.

  build                 Build the site into ./gh_pages (default)
  serve                 Serve the site live-reloading on :8000 instead of building it

  --lua-format check    Verify lua code fences are formatted without changing them
                        (default; reports a hint and exits non-zero when they are not)
  --lua-format fix      Reformat lua code fences in place before building
  --lua-format skip     Leave lua code fences alone and do not require gelatyx

  --                    Forward the remaining arguments verbatim to mkdocs
                        (e.g. ci/make-docs.sh serve -- -a 0.0.0.0:9000)
EOF
  exit "$exit_code"
}

function has_command() {
  hash "$1" 2>/dev/null
}

# Use the GH CLI to make an authenticated request if available, otherwise just do an ad-hoc curl.
# However, if we are called from within a GH actions workflow (BUILD_REASON is set),
# only use `gh` if GH_TOKEN is also set, otherwise it will refuse to run.
function ghapi() {
  if has_command gh && test \( -n "$BUILD_REASON" -a -n "$GH_TOKEN" \) -o -z "$BUILD_REASON"; then
    gh api "$1"
  else
    curl "https://api.github.com$1"
  fi
}

# Run docker/podman command with given args
docker_or_podman() {
  if has_command podman; then
    podman "$@"
  elif has_command docker; then
    docker "$@"
  else
    echo "Please install either podman or docker"
    exit 1
  fi
}

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

# Parse args: the build/serve mode, the lua-fence formatting mode, and any
# arguments to forward verbatim to mkdocs after a `--`.
MODE=build
LUA_FORMAT=check
mkdocs_args=()
# Run mkdocs from PATH (`direct`) instead of from a container; set by the nix wrapper.
MKDOCS_MODE="${WEZTERM_DOCS_MKDOCS:-container}"
while [[ $# -gt 0 ]] ; do
  case "$1" in
    build)
      MODE=build
      ;;
    serve)
      MODE=serve
      ;;
    --lua-format)
      shift
      LUA_FORMAT="${1:-}"
      ;;
    --)
      # Everything after a bare `--` goes verbatim to mkdocs; stop parsing.
      shift
      mkdocs_args=("$@")
      break
      ;;
    -h | --help)
      usage_and_exit 0
      ;;
    *)
      echo >&2 "unknown argument: $1"
      usage_and_exit 1 >&2
      ;;
  esac
  shift
done

if [[ "$LUA_FORMAT" != check && "$LUA_FORMAT" != fix && "$LUA_FORMAT" != skip ]] ; then
  echo >&2 "invalid --lua-format value: '$LUA_FORMAT' (expected 'check', 'fix' or 'skip')"
  exit 1
fi

# `skip` means neither gelatyx nor the fence list is needed at all.
lua_format_status=0
if [[ "$LUA_FORMAT" != skip ]] ; then
  if ! has_command gelatyx; then
    cargo install gelatyx --locked
  fi

  # Path to a temp file listing the markdown paths to feed gelatyx via --file-list.
  md_file_list_path=$(mktemp)
  trap 'rm "$md_file_list_path"' "EXIT"
  find docs -type f | grep -E '\.(markdown|md)$' > "$md_file_list_path"

  # gelatyx rewrites the lua fences in place; `--check` only reports whether they
  # already match. A check failure is latched and re-raised at the very end, so the
  # build/serve still runs and the offending line numbers stay visible above it.
  if [[ "$LUA_FORMAT" == fix ]] ; then
    gelatyx --language lua --file-list "$md_file_list_path" --language-config ci/stylua.toml
  else
    gelatyx --language lua --file-list "$md_file_list_path" --language-config ci/stylua.toml --check || lua_format_status=$?
    if [[ $lua_format_status -ne 0 ]] ; then
      echo >&2 "hint: unformatted lua code fences; re-run with --lua-format fix"
    fi
  fi
fi

set -ex

[[ -f /tmp/wezterm.releases.json ]] || ghapi /repos/wezterm/wezterm/releases > /tmp/wezterm.releases.json
[[ -f /tmp/wezterm.nightly.json ]] || ghapi /repos/wezterm/wezterm/releases/tags/nightly > /tmp/wezterm.nightly.json
ci/subst-release-info.py
ci/generate-docs.py

# Adjust path to pick up cargo/pip-installed binaries
PATH="$HOME/.local/bin:$PATH"

cp "assets/icon/terminal.png" docs/favicon.png
cp "assets/icon/wezterm-icon.svg" docs/favicon.svg
mkdir -p docs/fonts
cp assets/fonts/SymbolsNerdFontMono-Regular.ttf docs/fonts/

if [[ "$MKDOCS_MODE" == direct ]] ; then
  # Run mkdocs straight from PATH (the `make-docs` nix wrapper); no container.
  # Social cards stay off locally to keep the python environment lean.
  if [[ "$MODE" == serve ]] ; then
    mkdocs serve -a 127.0.0.1:8000 "${mkdocs_args[@]}"
  else
    CARDS="${CARDS:-false}" mkdocs build "${mkdocs_args[@]}"
  fi
else
  docker_or_podman build -t wezterm/mkdocs-material -f ci/Dockerfile.docs .

  if [[ "$MODE" == serve ]] ; then
    docker_or_podman run --rm -it -p8000:8000 -v "$PWD:/docs" wezterm/mkdocs-material serve -a 0.0.0.0:8000 "${mkdocs_args[@]}"
    #docker_or_podman run --rm -it --network=host -v ${PWD}:/docs wezterm/mkdocs-material $@
  else
    docker_or_podman run --rm -e CARDS=true -v "$PWD:/docs" wezterm/mkdocs-material build "${mkdocs_args[@]}"
  fi
fi

# Only a `check` run latches a failure to surface.
# `fix` rewrites the fences and `skip` leaves them alone, so neither may end the script with a
# non-zero status here.
if [[ "$LUA_FORMAT" == check && $lua_format_status -ne 0 ]] ; then
  exit $lua_format_status
fi
