# Dev tooling to build the WezTerm documentation site.
#
# Exposes `makeDocs`, a thin launcher that puts the mkdocs toolchain on PATH and
# hands off to ci/make-docs.sh in its direct (non-container) mode, plus the
# `gelatyx` markdown lua-formatter that the script invokes.
{ pkgs }:

let
  # gelatyx extracts and formats lua code fences inside markdown. It is not in
  # nixpkgs, so build it from the crates.io release.
  gelatyx = pkgs.rustPlatform.buildRustPackage rec {
    pname = "gelatyx";
    version = "0.3.0";

    src = pkgs.fetchCrate {
      inherit pname version;
      hash = "sha256-kCPEyGC9sOOgl24nQ8NhPI24YpPghPB4Nr07Ei1Pbo0=";
    };

    cargoHash = "sha256-yXGJIc5kKq4n6ytDzAUjFPlP7THwx1Jx6nrKjVO+9TE=";

    meta = {
      description = "Format code blocks inside the docs";
      homepage = "https://github.com/azzamsa/gelatyx";
      mainProgram = "gelatyx";
      platforms = pkgs.lib.platforms.unix;
    };
  };

  # The mkdocs-material stack declared in docs/mkdocs-base.yml. All plugins
  # must live in one interpreter environment, so build a single python.
  docsPython = pkgs.python3.withPackages (
    ps: with ps; [
      mkdocs-material
      mkdocs-macros-plugin
      mkdocs-include-markdown-plugin
      mkdocs-exclude
    ]
  );

  # mkdocs-exclude 1.0.2 reads mkdocs.config.config_options as a lazy submodule,
  # which does not exist until it is imported explicitly.
  # The .pth below is prepended to PYTHONPATH by make-docs, so the import happens
  # before the plugin class body is evaluated.
  # @2026-12 drop once nixpkgs ships an mkdocs-exclude compatible with mkdocs 1.6.
  excludeFix = pkgs.writeTextDir "_mkdocs_exclude_fix.pth" "import mkdocs.config.config_options";

  # Hand off to ci/make-docs.sh with the toolchain it needs already on PATH.
  # Meant to be run from the repository root (or with PRJ_ROOT pointing at it).
  makeDocs = pkgs.writeShellApplication {
    name = "make-docs";
    runtimeInputs = [
      docsPython
      pkgs.bash
      pkgs.coreutils
      pkgs.curl
      pkgs.findutils
      pkgs.gnugrep
      gelatyx
    ];
    text = ''
      # Run mkdocs from PATH instead of from the Docker image.
      export WEZTERM_DOCS_MKDOCS=direct

      # Let mkdocs-exclude import mkdocs.config.config_options up front.
      export PYTHONPATH="${excludeFix}''${PYTHONPATH:+:$PYTHONPATH}"

      repo_root="''${PRJ_ROOT:-$PWD}"
      if ! cd "$repo_root" ; then
        echo >&2 "cannot enter repository root: $repo_root"
        exit 1
      fi
      if [[ ! -f ci/make-docs.sh ]] ; then
        echo >&2 "not at the wezterm repository root (missing ci/make-docs.sh): $repo_root"
        exit 1
      fi

      exec ci/make-docs.sh "$@"
    '';
  };
in
{
  inherit gelatyx makeDocs;
}
