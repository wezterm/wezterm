#!/usr/bin/env python3
# Pin the docs' "nightly" references to a concrete nightly version, replacing the
# `{{since('nightly')}}` markers in the pages and the "nightly builds only" colorscheme notes.

from __future__ import annotations

import argparse
import glob
import re

# Nightly build id the docs are pinned to; bumped by hand when the docs should start
# referring to a newer nightly. Overridable with --nightly.
DEFAULT_NIGHTLY = "20240203-110809-5046fc22"

SINCE_RX = re.compile(re.escape("{{since('nightly'"), re.MULTILINE)

COLORSCHEME_DATA_PATH = "docs/colorschemes/data.json"


def parse_args() -> argparse.Namespace:
    """Parse the command line, taking the nightly build id from --nightly."""
    parser = argparse.ArgumentParser(
        description="Pin the docs' 'nightly' references to a concrete nightly version."
    )
    parser.add_argument(
        "--nightly",
        default=DEFAULT_NIGHTLY,
        help="nightly build id to substitute for 'nightly' (default: %(default)s)",
    )
    return parser.parse_args()


def update_docs_pages(nightly: str) -> None:
    """Replace the 'nightly' since-marker in every docs page with nightly."""
    for pattern in ("docs/**/*.md", "docs/**/*.markdown"):
        for filename in glob.glob(pattern, recursive=True):
            with open(filename) as f:
                content = f.read()

            adjusted = SINCE_RX.sub(f"{{{{since('{nightly}'", content)
            if content == adjusted:
                continue

            print(f"File {filename!r} has 'nightly' docs, updating..")
            with open(filename, "w") as f:
                f.write(adjusted)


def update_colorscheme_defs(nightly: str) -> None:
    """Replace the 'nightly builds only' note in the colorscheme data with nightly."""
    with open(COLORSCHEME_DATA_PATH) as f:
        content = f.read()

    updated = content.replace("nightly builds only", nightly)
    if updated == content:
        return

    print("One or more colorschemes mentioned 'nightly', updating..")
    with open(COLORSCHEME_DATA_PATH, "w") as f:
        f.write(updated)


def main() -> None:
    args = parse_args()

    print()
    print(f":: Updating files mentioning 'nightly', replace with {args.nightly!r}...")

    print()
    print(":: Updating docs pages...")
    update_docs_pages(args.nightly)

    print()
    print(":: Updating colorschemes definitions...")
    update_colorscheme_defs(args.nightly)

    print()
    print("Done!")
    print()


if __name__ == "__main__":
    main()
