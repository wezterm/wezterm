#!/usr/bin/env python3
# Render docs/releases.json, the substitution table the docs use for download links.
# Reads the stable and nightly release JSONs that ci/make-docs.sh caches in /tmp.

from __future__ import annotations

import json
import re
import typing as ty

CATEGORIZE = {
    r".centos(\d+)(:?\S+)?.rpm$": "centos\\1_rpm",
    r".fedora(\d+)(:?\S+)?.rpm$": "fedora\\1_rpm",
    r".el(\d+).x86_64.rpm$": "centos\\1_rpm",
    r".fc(\d+).x86_64.rpm$": "fedora\\1_rpm",
    r".opensuse_leap(.*).rpm$": "opensuse_leap_rpm",
    r".opensuse_tumbleweed(.*).rpm$": "opensuse_tumbleweed_rpm",
    r"Debian(\d+)(\.\d+)?\.deb$": "debian\\1_deb",
    r"Ubuntu(\d+)(\.\d+)?.AppImage$": "ubuntu\\1_AppImage",
    r"Ubuntu(\d+)(\.\d+)?.deb$": "ubuntu\\1_deb",
    r"Ubuntu(\d+)(\.\d+)?\.arm64\.deb$": "ubuntu\\1_arm64_deb",
    r"Debian(\d+)(\.\d+)?\.arm64\.deb$": "debian\\1_arm64_deb",
    r"Ubuntu20.04.tar.xz$": "linux_raw_bin",
    r"^wezterm-\d+-\d+-[a-f0-9]+.tar.xz$": "linux_raw_bin",
    r"src.tar.gz$": "src",
    r"^WezTerm-macos-.*.zip$": "macos_zip",
    r"^WezTerm-windows-.*.zip$": "windows_zip",
    r"^WezTerm-.*.setup.exe$": "windows_exe",
    r"alpine(\d+)\.(\d+)(:?-\S+)?.apk": "alpine\\1_\\2_apk",
}


class RawAsset(ty.TypedDict):
    """A release asset as returned by the GitHub releases API."""

    name: str
    browser_download_url: str


class RawRelease(ty.TypedDict):
    """A release as returned by the GitHub releases API."""

    tag_name: str
    prerelease: bool
    assets: list[RawAsset]


class CategorizedAsset(ty.NamedTuple):
    """One classified asset: its download url, filename, and archive directory name."""

    url: str
    name: str
    dir_name: str


class ReleaseInfoError(Exception):
    """Raised when the cached release info cannot be turned into a substitution table."""


def categorize(rel: RawRelease) -> dict[str, CategorizedAsset]:
    """Map each asset to its CATEGORIZE key, expanded with the regex captures."""
    downloads: dict[str, CategorizedAsset] = {}

    dir_name = f"wezterm-{rel['tag_name']}"
    for asset in rel["assets"]:
        url = asset["browser_download_url"]
        name = asset["name"]

        for pattern, template in CATEGORIZE.items():
            matches = re.search(pattern, name)
            if matches:
                kind = matches.expand(template)
                downloads[kind] = CategorizedAsset(url=url, name=name, dir_name=dir_name)

    return downloads


def pretty_json(o: ty.Any) -> str:
    """Render a value as sorted, indented JSON for error output."""
    return json.dumps(o, indent=4, sort_keys=True, separators=(",", ":"))


def build_subst(
    subst: dict[str, str],
    stable: str,
    categorized: dict[str, CategorizedAsset],
) -> None:
    """Add the `<kind>_<stable>` url, asset name, and archive dir entries for every classified asset."""
    for kind, asset in categorized.items():
        asset_key = f"{kind}_{stable}"
        subst[asset_key] = asset.url
        subst[f"{asset_key}_asset"] = asset.name
        subst[f"{asset_key}_dir"] = asset.dir_name


def load_release_info() -> None:
    """Write the substitution table to docs/releases.json from the JSON cached in /tmp."""
    with open("/tmp/wezterm.releases.json") as f:
        release_info: list[RawRelease | str] = json.load(f)

    with open("/tmp/wezterm.nightly.json") as f:
        nightly: RawRelease = json.load(f)

    latest: RawRelease | None = None
    for rel in release_info:
        # A GitHub error response decodes to an object, which iterates as its keys,
        # so a bare string here means the payload was not a release list.
        if isinstance(rel, str):
            print("Error", pretty_json(release_info))
            raise ReleaseInfoError("Error obtaining release info")

        if rel["prerelease"]:
            continue
        latest = rel
        break

    if latest is None:
        raise ReleaseInfoError("no stable release found in the release info")

    subst: dict[str, str] = {}
    build_subst(subst, stable="stable", categorized=categorize(latest))
    build_subst(subst, stable="nightly", categorized=categorize(nightly))

    with open("docs/releases.json", "w") as output:
        json.dump(subst, output)


if __name__ == "__main__":
    load_release_info()
