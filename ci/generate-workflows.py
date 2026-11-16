#!/usr/bin/env python3
# Generate the per-target GitHub Actions workflows into .github/workflows/gen_*.yml.
# The target matrix and job templates live here; the generated YAML is checked in.

from __future__ import annotations

import abc
import glob
import importlib
import os
import typing as ty
from collections.abc import Callable
from copy import deepcopy
from typing import TextIO

# The build from this target will be pushed to the gemfury APT repo
GEMFURY_TARGET = "ubuntu:22.04"
# The build from this target will be baked into the AppImage
# This target is also used for updating the flathub & linuxbrew repos
APPIMAGE_TARGET = "ubuntu:26.04"

TRIGGER_PATHS = [
    "**/*.rs",
    "**/Cargo.lock",
    "**/Cargo.toml",
    ".cargo/config.toml",
    "assets/fonts/**/*",
    "assets/icon/*",
    "ci/deploy.sh",
]

TRIGGER_PATHS_APPIMAGE = [
    "ci/appimage.sh",
    "ci/appstreamcli",
    "ci/source-archive.sh",
]

TRIGGER_PATHS_UNIX = [
    "assets/open-wezterm-here",
    "assets/shell-completion/**/*",
    "assets/shell-integration/**/*",
    "assets/wezterm-nautilus.py",
    "assets/wezterm.appdata.xml",
    "assets/wezterm.desktop",
    "get-deps",
    "ci/tag-name.sh",
    "termwiz/data/wezterm.terminfo",
]

TRIGGER_PATHS_MAC = [
    "assets/macos/**/*",
    "ci/macos-entitlement.plist",
    "get-deps",
    "ci/tag-name.sh",
]

TRIGGER_PATHS_WIN = [
    "assets/windows/**/*",
    "ci/windows-installer.iss",
]


def yaml_scalar(v: object, depth: int = 0) -> str:
    """Render v as a YAML scalar, indenting block scalars by depth levels."""
    if v is True:
        return "true"
    if v is False:
        return "false"
    if v is None:
        return "nil"

    if isinstance(v, str):
        if "\n" in v:
            indent = "  " * depth
            result = ""
            for line in v.splitlines():
                result = result + "\n" + (f"{indent}{line}" if line else "")
            return "|" + result
        # This is hideous
        if '"' in v:
            return "'" + v + "'"
        return '"' + v + '"'

    return str(v)


class CacheParams(ty.TypedDict):
    """Parameters for the actions/cache action."""

    path: str
    key: str


class SccacheParams(ty.TypedDict):
    """Parameters for the sccache action."""

    version: str


class CheckoutParams(ty.TypedDict):
    """Parameters for the actions/checkout action."""

    submodules: ty.NotRequired[str]


InstallCrateParams = ty.TypedDict(
    "InstallCrateParams",
    {
        "crate": str,
        "cache-key": str,
        "version": ty.NotRequired[str],
    },
)


class Step(abc.ABC):
    """A single workflow step that renders itself as a YAML list item."""

    name: str

    @abc.abstractmethod
    def render(self, f: TextIO, depth: int = 0) -> None:
        """Write this step as YAML to f, indented by depth levels."""


class RunStep(Step):
    run: str
    shell: str
    env: dict[str, str] | None
    condition: str | None

    def __init__(
        self,
        name: str,
        run: str,
        shell: str = "bash",
        env: dict[str, str] | None = None,
        condition: str | None = None,
    ) -> None:
        self.name = name
        self.run = run
        self.shell = shell
        self.env = env
        self.condition = condition

    def render(self, f: TextIO, depth: int = 0) -> None:
        indent = "  " * depth
        f.write(f"{indent}- name: {yaml_scalar(self.name)}\n")
        if self.condition:
            f.write(f"{indent}  if: {self.condition}\n")
        if self.env:
            f.write(f"{indent}  env:\n")
            keys = list(self.env.keys())
            keys.sort()
            for k in keys:
                v = self.env[k]
                f.write(f"{indent}    {k}: {v}\n")
        if self.shell:
            f.write(f"{indent}  shell: {self.shell}\n")

        run = self.run

        f.write(f"{indent}  run: {yaml_scalar(run, depth + 2)}\n")


class ActionStep(Step):
    action: str
    comment: str | None
    params: ty.Mapping[str, object] | None
    env: dict[str, str] | None
    condition: str | None
    id: str | None

    def __init__(
        self,
        name: str,
        action: str,
        params: ty.Mapping[str, object] | None = None,
        env: dict[str, str] | None = None,
        condition: str | None = None,
        id: str | None = None,
        comment: str | None = None,
    ) -> None:
        self.name = name
        self.action = action
        self.comment = comment
        self.params = params
        self.env = env
        self.condition = condition
        self.id = id

    def render(self, f: TextIO, depth: int = 0) -> None:
        indent = "  " * depth
        if self.comment:
            for line in self.comment.splitlines():
                f.write(f"{indent}# {line}\n".replace("# \n", "#\n"))
        f.write(f"{indent}- name: {yaml_scalar(self.name)}\n")
        f.write(f"{indent}  uses: {self.action}\n")
        if self.id:
            f.write(f"{indent}  id: {self.id}\n")
        if self.condition:
            f.write(f"{indent}  if: {self.condition}\n")
        if self.params:
            f.write(f"{indent}  with:\n")
            for k, v in self.params.items():
                f.write(f"{indent}    {k}: {yaml_scalar(v, depth + 3)}\n")
        if self.env:
            f.write(f"{indent}  env:\n")
            for k, v in self.env.items():
                f.write(f"{indent}    {k}: {yaml_scalar(v, depth + 3)}\n")


class CacheStep(ActionStep):
    def __init__(self, name: str, path: str, key: str, id: str | None = None) -> None:
        params: CacheParams = {"path": path, "key": key}
        super().__init__(name, action="actions/cache@v4", params=params, id=id)


WINDOWS_SCCACHE_PIN_COMMENT = """\
sccache is pinned to v0.16.0 on Windows. sccache 0.17 and later expand
cargo's rustc argfile and then spawn rustc with the full command line,
which is over the Windows limit when building `mux` and fails with
"The filename or extension is too long" (os error 206).
Remove the pin once a fixed sccache is released:
https://github.com/mozilla/sccache/issues/2787"""


class SccacheStep(ActionStep):
    def __init__(
        self, name: str, version: str | None = None, comment: str | None = None
    ) -> None:
        params: SccacheParams | None = {"version": version} if version else None
        super().__init__(
            name,
            action="mozilla-actions/sccache-action@v0.0.9",
            params=params,
            comment=comment,
        )


class CheckoutStep(ActionStep):
    def __init__(
        self,
        name: str = "checkout repo",
        submodules: bool = True,
        container: str | None = None,
    ) -> None:
        params: CheckoutParams = {}
        if submodules:
            params["submodules"] = "recursive"
        super().__init__(name, action="actions/checkout@v5", params=params)


class InstallCrateStep(ActionStep):
    def __init__(self, crate: str, key: str, version: str | None = None) -> None:
        params: InstallCrateParams = {"crate": crate, "cache-key": key}
        if version is not None:
            params["version"] = version
        super().__init__(
            f"Install {crate} from Cargo",
            action="baptiste0928/cargo-install@v3",
            params=params,
        )


class Job:
    """A workflow job holding an ordered list of steps."""

    runs_on: str
    container: str | None
    steps: list[Step]
    env: dict[str, str] | None

    def __init__(
        self,
        runs_on: str,
        container: str | None = None,
        steps: list[Step] | None = None,
        env: dict[str, str] | None = None,
    ) -> None:
        self.runs_on = runs_on
        self.container = container
        self.steps = steps or []
        self.env = env

    def render(self, f: TextIO, depth: int = 0) -> None:
        f.write("\n    steps:\n")
        for index, step in enumerate(self.steps):
            # Steps are separated by a blank line; the first one has none.
            if index > 0:
                f.write("\n")
            step.render(f, depth)


class Target:
    """One build target, rendering the jobs and steps its platform needs."""

    name: str
    os: str
    container: str | None
    bootstrap_git: bool
    rust_target: str | None
    continuous_only: bool
    app_image: bool
    env: dict[str, str]
    is_tag: bool

    def __init__(
        self,
        name: str | None = None,
        os: str = "ubuntu-latest",
        container: str | None = None,
        bootstrap_git: bool = False,
        rust_target: str | None = None,
        continuous_only: bool = False,
        is_tag: bool = False,
    ) -> None:
        if not name:
            if container:
                name = container
            else:
                name = os
        self.name = name.replace(":", "")
        self.os = os
        self.container = container
        self.bootstrap_git = bootstrap_git
        self.rust_target = rust_target
        self.continuous_only = continuous_only
        self.app_image = container == APPIMAGE_TARGET
        self.env = {}
        self.is_tag = is_tag

    def render_env(self, f: TextIO, depth: int = 0) -> None:
        self.global_env()
        if self.env:
            indent = "    "
            f.write(f"{indent}env:\n")
            for k, v in self.env.items():
                f.write(f"{indent}  {k}: {yaml_scalar(v, depth + 3)}\n")

    def uses_yum(self) -> bool:
        if "fedora" in self.name:
            return True
        if "centos" in self.name:
            return True
        return False

    def uses_apt(self) -> bool:
        if "ubuntu" in self.name:
            return True
        if "debian" in self.name:
            return True
        return False

    def uses_apk(self) -> bool:
        if "alpine" in self.name:
            return True
        return False

    def uses_zypper(self) -> bool:
        if "suse" in self.name:
            return True
        return False

    def needs_sudo(self) -> bool:
        if not self.container and self.uses_apt():
            return True
        return False

    def install_system_package(self, name: str) -> list[Step]:
        installer = None
        if self.uses_yum():
            installer = "yum"
        elif self.uses_apt():
            installer = "apt-get"
        elif self.uses_apk():
            installer = "apk"
        elif self.uses_zypper():
            installer = "zypper"
        else:
            return []
        if self.needs_sudo():
            installer = f"sudo -n {installer}"
        if self.uses_apk():
            return [RunStep(f"Install {name}", f"{installer} add {name}")]
        else:
            return [RunStep(f"Install {name}", f"{installer} install -y {name}")]

    def install_curl(self) -> list[Step]:
        if (
            self.uses_yum()
            or self.uses_apk()
            or self.uses_zypper()
            or (self.uses_apt() and self.container)
        ):
            if self.container and "centos:stream9" in self.container:
                return self.install_system_package("curl-minimal")
            else:
                return self.install_system_package("curl")
        return []

    def install_openssh_server(self) -> list[Step]:
        steps: list[Step] = []
        if (
            self.uses_yum()
            or self.uses_zypper()
            or (self.uses_apt() and self.container)
        ):
            steps += [
                RunStep("Ensure /run/sshd exists", "mkdir -p /run/sshd"),
                *self.install_system_package("openssh-server")
            ]
        if self.uses_apk():
            steps += self.install_system_package("openssh")
        return steps

    def install_newer_compiler(self) -> list[Step]:
        steps: list[Step] = []
        if self.name == "centos7":
            steps.append(
                RunStep(
                    "Install SCL",
                    "yum install -y centos-release-scl-rh",
                )
            )
            steps.append(
                RunStep(
                    "Update compiler",
                    "yum install -y devtoolset-9-gcc devtoolset-9-gcc-c++",
                )
            )
        return steps

    def install_git(self) -> list[Step]:
        steps: list[Step] = []
        if self.bootstrap_git:
            GIT_VERS = "2.26.2"
            steps.append(
                CacheStep(
                    "Cache Git installation",
                    path="/usr/local/git",
                    key=f"{self.name}-git-{GIT_VERS}",
                )
            )

            pre_reqs = ""
            if self.uses_yum():
                pre_reqs = "yum install -y wget curl-devel expat-devel gettext-devel openssl-devel zlib-devel gcc perl-ExtUtils-MakeMaker make"
            elif self.uses_apt():
                pre_reqs = "apt-get install -y wget libcurl4-openssl-dev libexpat-dev gettext libssl-dev libz-dev gcc libextutils-autoinstall-perl make"
            elif self.uses_zypper():
                pre_reqs = "zypper install -y wget libcurl-devel libexpat-devel gettext-tools libopenssl-devel zlib-devel gcc perl-ExtUtils-MakeMaker make"

            steps.append(
                RunStep(
                    name="Install Git from source",
                    shell="bash",
                    run=f"""{pre_reqs}
if test ! -x /usr/local/git/bin/git ; then
    cd /tmp
    wget https://github.com/git/git/archive/v{GIT_VERS}.tar.gz
    tar xzf v{GIT_VERS}.tar.gz
    cd git-{GIT_VERS}
    make prefix=/usr/local/git install
fi
ln -s /usr/local/git/bin/git /usr/local/bin/git""",
                )
            )

        else:
            if "tumbleweed" in self.name:
                # git-core requires /usr/bin/which and that gets satisfied
                # by busybox-which by default, which blocks installing
                # rpmbuild, which depends on the which rpm directly,
                # but that is blocked by the conflicting busybox-which rpm.
                # So we explicitly install which here now
                steps += self.install_system_package("which")

            steps += self.install_system_package("git")

        return steps

    def install_rust(self, cache: bool = True, toolchain: str = "stable") -> list[Step]:
        params: dict[str, str] = {}
        if self.rust_target:
            params["target"] = self.rust_target
        steps: list[Step] = []
        # Manually setup rust toolchain in CentOS7 curl is too old for the action
        if "centos7" in self.name:
            steps += [
                RunStep(
                    name="Install Rustup",
                    run="""
if ! command -v rustup &>/dev/null; then
  curl --proto '=https' --tlsv1.2 --retry 10 -fsSL "https://sh.rustup.rs" | sh -s -- --default-toolchain none -y
  echo "${CARGO_HOME:-$HOME/.cargo}/bin" >> $GITHUB_PATH
fi
""",
                ),
                RunStep(
                    name="Setup Toolchain",
                    run=f"""
rustup toolchain install {toolchain} --profile minimal --no-self-update
rustup default {toolchain}
""",
                ),
            ]
        elif "macos" in self.name:
            steps += [
                RunStep(
                    name="Install Rust (ARM)",
                    run="rustup target add aarch64-apple-darwin",
                ),
                RunStep(
                    name="Install Rust (Intel)",
                    run="rustup target add x86_64-apple-darwin",
                )
            ]
        else:
            steps += [
                ActionStep(
                    name="Install Rust",
                    action=f"dtolnay/rust-toolchain@{toolchain}",
                    params=params,
                ),
            ]
        if cache:
            steps += [
                SccacheStep(
                    name="Compile with sccache",
                    **(
                        {
                            "version": "v0.16.0",
                            "comment": WINDOWS_SCCACHE_PIN_COMMENT,
                        }
                        if "windows" in self.name
                        else {}
                    ),
                ),
                # Cache vendored dependencies
                CacheStep(
                    name="Cache Rust Dependencies",
                    path="vendor\n.cargo/config",
                    key="cargo-deps-${{ hashFiles('**/Cargo.lock') }}",
                    id="cache-cargo-vendor",
                ),
                # Vendor dependencies
                RunStep(
                    name="Vendor dependencies",
                    condition="steps.cache-cargo-vendor.outputs.cache-hit != 'true'",
                    run="cargo vendor --locked --versioned-dirs >> .cargo/config",
                ),
            ]
        return steps

    def install_system_deps(self) -> list[Step]:
        if "win" in self.name:
            return []
        sudo = "sudo -n " if self.needs_sudo() else ""
        return [
            RunStep(
                name="Install System Deps",
                run=f"{sudo}env CI=yes PATH=$PATH ./get-deps",
            )
        ]

    def fixup_windows_path(self, cmd: str) -> str:
        if "win" in self.name:
            return "PATH C:\\Strawberry\\perl\\bin;%PATH%\n" + cmd
        return cmd

    def build_all_release(self) -> list[Step]:
        bin_crates = [
            "wezterm",
            "wezterm-gui",
            "wezterm-mux-server",
            "strip-ansi-escapes",
        ]
        steps: list[Step] = []
        for bin in bin_crates:
            if "win" in self.name:
                steps += [
                    RunStep(
                        name=f"Build {bin} (Release mode)",
                        shell="cmd",
                        run=self.fixup_windows_path(f"cargo build -p {bin} --release"),
                    )
                ]
            elif "macos" in self.name:
                steps += [
                    RunStep(
                        name=f"Build {bin} (Release mode Intel)",
                        run=f"cargo build --target x86_64-apple-darwin -p {bin} --release",
                    ),
                    RunStep(
                        name=f"Build {bin} (Release mode ARM)",
                        run=f"cargo build --target aarch64-apple-darwin -p {bin} --release",
                    ),
                ]
            else:
                if self.name == "centos7":
                    enable = "source /opt/rh/devtoolset-9/enable && "
                else:
                    enable = ""
                steps += [
                    RunStep(
                        name=f"Build {bin} (Release mode)",
                        run=enable + f"cargo build -p {bin} --release",
                    )
                ]
        return steps

    def test_all(self) -> list[Step]:
        target = ""
        if "macos" in self.name:
            target = " --target=x86_64-apple-darwin"
        prefix = ""
        if self.name == "centos7":
            prefix = "source /opt/rh/devtoolset-9/enable\n"
        run = prefix + "cargo nextest run --all --no-fail-fast" + target
        run_no_std = prefix + "cargo nextest run -p wezterm-escape-parser" + target
        steps: list[Step] = [
            # Install cargo-nextest
            InstallCrateStep("cargo-nextest", key=self.name),
            # Run tests
            RunStep(name="Test", run=self.fixup_windows_path(run), shell="cmd")
            if "win" in self.name
            else RunStep(name="Test", run=run),
        ]
        if "win" not in self.name:
            steps += [
                RunStep(name="Test wezterm-escape-parser (no_std)", run=run_no_std)
            ]
        return steps

    def package(self, trusted: bool = False) -> list[Step]:
        steps: list[Step] = []
        deploy_env = None
        if trusted and ("mac" in self.name):
            deploy_env = {
                "MACOS_CERT": "${{ secrets.MACOS_CERT }}",
                "MACOS_CERT_PW": "${{ secrets.MACOS_CERT_PW }}",
                "MACOS_TEAM_ID": "${{ secrets.MACOS_TEAM_ID }}",
                "MACOS_APPLEID": "${{ secrets.MACOS_APPLEID }}",
                "MACOS_APP_PW": "${{ secrets.MACOS_APP_PW }}",
            }
        steps = [RunStep("Package", "bash ci/deploy.sh", env=deploy_env)]
        if self.app_image:
            # AppImage needs fuse and the file command
            steps += self.install_system_package("libfuse2")
            steps += self.install_system_package("file")
            steps.append(RunStep("Source Tarball", "bash ci/source-archive.sh"))
            steps.append(RunStep("Build AppImage", "bash ci/appimage.sh"))
        return steps

    def upload_artifact(self) -> list[Step]:
        steps: list[Step] = []

        if self.uses_yum():
            steps.append(
                RunStep(
                    "Move RPM",
                    "mv ~/rpmbuild/RPMS/*/*.rpm .",
                )
            )
        elif self.uses_apk():
            steps += [
                # Add the distro name/version into the filename
                RunStep(
                    "Rename APKs",
                    f"mv ~/packages/wezterm/x86_64/*.apk $(echo ~/packages/wezterm/x86_64/*.apk | sed -e 's/wezterm-/wezterm-{self.name}-/')",
                ),
                # Move it to the repo dir
                RunStep(
                    "Move APKs",
                    "mv ~/packages/wezterm/x86_64/*.apk .",
                ),
                # Move and rename the keys
                RunStep(
                    "Move APK keys",
                    f"mv ~/.abuild/*.pub wezterm-{self.name}.pub",
                ),
            ]
        elif self.uses_zypper():
            steps.append(
                RunStep(
                    "Move RPM",
                    "mv /usr/src/packages/RPMS/*/*.rpm .",
                )
            )

        patterns = self.asset_patterns()
        paths = "\n".join(patterns)

        return [
            *steps,
            ActionStep(
                "Upload artifact",
                action="actions/upload-artifact@v7",
                params={"name": self.name, "path": paths},
            ),
        ]

    def asset_patterns(self) -> list[str]:
        patterns: list[str] = []
        if self.uses_yum() or self.uses_zypper():
            patterns += ["wezterm-*.rpm"]
        elif "win" in self.name:
            patterns += ["WezTerm-*.zip", "WezTerm-*.exe"]
        elif "mac" in self.name:
            patterns += ["WezTerm-*.zip"]
        elif ("ubuntu" in self.name) or ("debian" in self.name):
            patterns += ["wezterm-*.deb", "wezterm-*.xz"]
        elif "alpine" in self.name:
            patterns += ["wezterm-*.apk"]
            if self.is_tag:
                patterns.append("*.pub")

        if self.app_image:
            patterns.append("*src.tar.gz")
            patterns.append("*.AppImage")
            #patterns.append("*.zsync") broken upstream: <https://github.com/linuxdeploy/linuxdeploy/issues/309>
        return patterns

    def upload_artifact_nightly(self) -> list[Step]:
        steps: list[Step] = []

        if self.uses_yum() or self.uses_zypper():

            rpmbuild = "~/rpmbuild/RPMS/*"
            if self.uses_zypper():
                rpmbuild = "/usr/src/packages/RPMS/*"

            script = ""
            # Note that 'wezterm' MUST be last in this list,
            # otherwise the globbing will mess things up
            for pkg in ['wezterm-common', 'wezterm-gui', 'wezterm-mux-server', 'wezterm']:
                script = script + f"mv {rpmbuild}/{pkg}-*.rpm {pkg}-nightly-{self.name}.rpm\n"

            steps.append(
                RunStep(
                    "Move RPM",
                    script
                )
            )
        elif self.uses_apk():
            steps.append(
                RunStep(
                    "Move APKs",
                    f"mv ~/packages/wezterm/x86_64/*.apk wezterm-nightly-{self.name}.apk",
                )
            )

        patterns = self.asset_patterns()
        paths = "\n".join(patterns)

        return [
            *steps,
            ActionStep(
                "Upload artifact",
                action="actions/upload-artifact@v7",
                params={"name": self.name, "path": paths, "retention-days": 5},
            ),
        ]

    def upload_asset_nightly(self) -> list[Step]:
        steps: list[Step] = []

        patterns = self.asset_patterns()
        checksum = RunStep(
            "Checksum",
            f"for f in {' '.join(patterns)} ; do sha256sum $f > $f.sha256 ; done",
        )

        patterns.append("*.sha256")
        glob = " ".join(patterns)

        if self.container == GEMFURY_TARGET:
            steps += [
                RunStep(
                    "Upload to gemfury",
                    "for f in wezterm*.deb ; do curl -i -F package=@$f https://$FURY_TOKEN@push.fury.io/wez/ ; done",
                    env={"FURY_TOKEN": "${{ secrets.FURY_TOKEN }}"},
                ),
            ]

        return [
            ActionStep(
                "Download artifact",
                action="actions/download-artifact@v8",
                params={"name": self.name},
            ),
            checksum,
            RunStep(
                "Upload to Nightly Release",
                f"bash ci/retry.sh gh release upload --clobber nightly {glob}",
                env={"GITHUB_TOKEN": "${{ secrets.GITHUB_TOKEN }}"},
            ),
            *steps
        ]

    def upload_asset_tag(self) -> list[Step]:
        steps: list[Step] = []

        patterns = self.asset_patterns()
        checksum = RunStep(
            "Checksum",
            f"for f in {' '.join(patterns)} ; do sha256sum $f > $f.sha256 ; done",
        )

        patterns.append("*.sha256")
        glob = " ".join(patterns)

        if self.container == GEMFURY_TARGET:
            steps += [
                RunStep(
                    "Upload to gemfury",
                    "for f in wezterm*.deb ; do curl -i -F package=@$f https://$FURY_TOKEN@push.fury.io/wez/ ; done",
                    env={"FURY_TOKEN": "${{ secrets.FURY_TOKEN }}"},
                ),
            ]

        return [
            *steps,
            ActionStep(
                "Download artifact",
                action="actions/download-artifact@v8",
                params={"name": self.name},
            ),
            checksum,
            RunStep(
                "Create pre-release",
                "bash ci/retry.sh bash ci/create-release.sh $(ci/tag-name.sh)",
                env={
                    "GITHUB_TOKEN": "${{ secrets.GITHUB_TOKEN }}",
                },
            ),
            RunStep(
                "Upload to Tagged Release",
                f"bash ci/retry.sh gh release upload --clobber $(ci/tag-name.sh) {glob}",
                env={
                    "GITHUB_TOKEN": "${{ secrets.GITHUB_TOKEN }}",
                },
            ),
        ]

    def create_flathub_pr(self) -> list[Step]:
        if not self.app_image:
            return []
        return [
            ActionStep(
                "Checkout flathub/org.wezfurlong.wezterm",
                action="actions/checkout@v5",
                params={
                    "repository": "flathub/org.wezfurlong.wezterm",
                    "path": "flathub",
                    "token": "${{ secrets.GH_PAT }}",
                },
            ),
            RunStep(
                "Create flathub commit and push",
                "bash ci/make-flathub-pr.sh",
            ),
            RunStep(
                "Submit PR",
                'cd flathub && gh pr create --fill --body "PR automatically created by release automation in the wezterm repo"',
                env={
                    "GITHUB_TOKEN": "${{ secrets.GH_PAT }}",
                },
            ),
        ]

    def create_winget_pr(self, nightly: bool = False) -> list[Step]:
        steps: list[Step] = []
        if "windows" in self.name:
            if nightly:
                manifest_name = "Update nightly winget manifest and push to fork"
                manifest_run = "bash ci/make-winget-pr.sh winget-pkgs WezTerm-nightly-setup.exe nightly"
                # The continuous workflow also runs on every push to main;
                # only publish to winget from the scheduled nightly build so
                # that we don't open a winget-pkgs PR for every commit.
                condition = "github.event_name == 'schedule'"
            else:
                manifest_name = "Create winget manifest and push to fork"
                manifest_run = "bash ci/make-winget-pr.sh winget-pkgs WezTerm-*.exe"
                condition = None
            steps += [
                ActionStep(
                    "Checkout winget-pkgs",
                    action="actions/checkout@v5",
                    params={
                        "repository": "wez/winget-pkgs",
                        "path": "winget-pkgs",
                        "token": "${{ secrets.GH_PAT }}",
                    },
                    condition=condition,
                ),
                RunStep(
                    "Setup email for winget repo",
                    "cd winget-pkgs && git config user.email wez@wezfurlong.org",
                    condition=condition,
                ),
                RunStep(
                    "Setup name for winget repo",
                    "cd winget-pkgs && git config user.name 'Wez Furlong'",
                    condition=condition,
                ),
                RunStep(
                    manifest_name,
                    manifest_run,
                    condition=condition,
                ),
                RunStep(
                    "Submit PR",
                    'cd winget-pkgs && gh pr create --fill --body "PR automatically created by release automation in the wezterm repo"',
                    env={
                        "GITHUB_TOKEN": "${{ secrets.GH_PAT }}",
                    },
                    condition=condition,
                ),
            ]

        return steps

    def update_homebrew_tap(self) -> list[Step]:
        steps: list[Step] = []
        if "macos" in self.name:
            steps += [
                ActionStep(
                    "Checkout homebrew tap",
                    action="actions/checkout@v5",
                    params={
                        "repository": "wez/homebrew-wezterm",
                        "path": "homebrew-wezterm",
                        "token": "${{ secrets.GH_PAT }}",
                    },
                ),
                RunStep(
                    "Update homebrew tap formula",
                    "cp wezterm.rb homebrew-wezterm/Casks/wezterm.rb",
                ),
                ActionStep(
                    "Commit homebrew tap changes",
                    action="stefanzweifel/git-auto-commit-action@v5",
                    params={
                        "commit_message": "Automated update to match latest tag",
                        "repository": "homebrew-wezterm",
                    },
                ),
            ]
        elif self.app_image:
            steps += [
                ActionStep(
                    "Checkout linuxbrew tap",
                    action="actions/checkout@v5",
                    params={
                        "repository": "wez/homebrew-wezterm-linuxbrew",
                        "path": "linuxbrew-wezterm",
                        "token": "${{ secrets.GH_PAT }}",
                    },
                ),
                RunStep(
                    "Update linuxbrew tap formula",
                    "cp wezterm-linuxbrew.rb linuxbrew-wezterm/Formula/wezterm.rb",
                ),
                ActionStep(
                    "Commit linuxbrew tap changes",
                    action="stefanzweifel/git-auto-commit-action@v5",
                    params={
                        "commit_message": "Automated update to match latest tag",
                        "repository": "linuxbrew-wezterm",
                    },
                ),
            ]

        return steps

    def global_env(self) -> None:
        self.env["CARGO_INCREMENTAL"] = "0"
        self.env["SCCACHE_GHA_ENABLED"] = "true"
        self.env["RUSTC_WRAPPER"] = "sccache"
        if "macos" in self.name:
            self.env["MACOSX_DEPLOYMENT_TARGET"] = "10.12"
        if "alpine" in self.name:
            self.env["RUSTFLAGS"] = "-C target-feature=-crt-static"
        if "win" in self.name:
            self.env["RUSTUP_WINDOWS_PATH_ADD_BIN"] = "1"

    def prep_environment(self) -> list[Step]:
        steps: list[Step] = []
        sudo = "sudo -n " if self.needs_sudo() else ""
        if self.uses_apt():
            if self.container:
                steps += [
                    RunStep(
                        "set APT to non-interactive",
                        "echo 'debconf debconf/frontend select Noninteractive' | debconf-set-selections",
                    ),
                ]
            steps += [
                RunStep("Update APT", f"{sudo}apt update"),
            ]

        if self.uses_zypper() and self.container:
            steps += [
                RunStep(
                    "Seed GITHUB_PATH to work around possible @action/core bug",
                    'echo "$PATH:/bin:/usr/bin" >> $GITHUB_PATH',
                ),
                RunStep(
                    "Install util-linux",
                    "zypper install -y util-linux",
                ),
            ]
        if self.container:
            if ("fedora" in self.container) or (
                ("centos" in self.container) and ("centos7" not in self.container)
            ):
                steps += [
                    RunStep(
                        "Install config manager",
                        "dnf install -y 'dnf-command(config-manager)'",
                    ),
                ]
            if "centos:stream8" in self.container:
                steps += [
                    RunStep(
                        "Enable PowerTools",
                        "dnf config-manager --set-enabled powertools",
                    ),
                ]
            if "centos:stream9" in self.container:
                steps += [
                    # This holds the xcb bits
                    RunStep(
                        "Enable CRB repo for X bits",
                        "dnf config-manager --set-enabled crb",
                    ),
                ]
            if "alpine" in self.container:
                steps += [
                    RunStep(
                        "Upgrade system",
                        "apk upgrade --update-cache",
                        shell="sh",
                    ),
                    RunStep(
                        "Install CI dependencies",
                        "apk add nodejs zstd wget bash coreutils tar findutils",
                        shell="sh",
                    ),
                    RunStep(
                        "Allow root login",
                        "sed 's/root:!/root:*/g' -i /etc/shadow",
                    ),
                ]
            if "opensuse" in self.container:
                steps += [
                    # This holds the xcb bits
                    RunStep(
                        "Install tar",
                        "zypper install -yl tar gzip",
                    ),
                ]

        steps += self.install_newer_compiler()
        steps += self.install_git()
        steps += self.install_curl()

        if self.uses_apt() and self.container:
            steps += [
                RunStep("Update APT", f"{sudo}apt update"),
            ]

        steps += self.install_openssh_server()
        steps += self.checkout()
        # We should be able to cache mac builds now?
        steps += self.install_rust()
        steps += self.install_system_deps()
        return steps

    def pull_request(self) -> tuple[Job, Job | None]:
        steps = self.prep_environment()
        steps += self.build_all_release()
        steps += self.test_all()
        steps += self.package()
        steps += self.upload_artifact()

        return (
            Job(
                runs_on=self.os,
                container=self.container,
                steps=steps,
                env=self.env,
            ),
            None,
        )

    def checkout(self, submodules: bool = True) -> list[Step]:
        steps: list[Step] = []
        if self.container:
            steps += [
                RunStep(
                    "Workaround git permissions issue",
                    "git config --global --add safe.directory /__w/wezterm/wezterm",
                )
            ]
        steps += [CheckoutStep(submodules=submodules, container=self.container)]
        return steps

    def continuous(self) -> tuple[Job, Job | None]:
        steps = self.prep_environment()
        steps += self.build_all_release()
        steps += self.test_all()
        steps += self.package(trusted=True)
        steps += self.upload_artifact_nightly()

        self.env["BUILD_REASON"] = "Schedule"

        uploader = Job(
            runs_on="ubuntu-latest",
            steps=self.checkout(submodules=False)
            + self.upload_asset_nightly()
            + self.create_winget_pr(nightly=True),
        )

        return (
            Job(
                runs_on=self.os,
                container=self.container,
                steps=steps,
                env=self.env,
            ),
            uploader,
        )

    def tag(self) -> tuple[Job, Job | None]:
        steps = self.prep_environment()
        steps += self.build_all_release()
        steps += self.test_all()
        steps += self.package(trusted=True)
        steps += self.upload_artifact()

        uploader = Job(
            runs_on="ubuntu-latest",
            steps=self.checkout(submodules=False)
            + self.update_homebrew_tap()
            + self.upload_asset_tag()
            + self.create_winget_pr()
            + self.create_flathub_pr(),
        )

        return (
            Job(
                runs_on=self.os,
                container=self.container,
                steps=steps,
                env=self.env,
            ),
            uploader,
        )


TARGETS: list[Target] = [
    Target(container="ubuntu:22.04", continuous_only=True),
    Target(container="ubuntu:24.04", continuous_only=True),
    Target(container="ubuntu:26.04", continuous_only=True),
    Target(container="debian:12", continuous_only=True),
    Target(name="centos9", container="quay.io/centos/centos:stream9"),
    Target(name="macos", os="macos-latest"),
    # https://fedoraproject.org/wiki/End_of_life?rd=LifeCycle/EOL
    Target(container="fedora:41"),
    # Target(container="alpine:3.15"),

    Target(name="windows", os="windows-2025", rust_target="x86_64-pc-windows-msvc"),
]


def generate_actions(
    namer: Callable[[Target], str],
    jobber: Callable[[Target], tuple[Job, Job | None]],
    trigger: str,
    is_continuous: bool,
    is_tag: bool = False,
) -> None:
    """Generate one workflow file per target, named by namer and populated by jobber.

    Every target is deep-copied first, because the Target methods that build the
    steps mutate it. Raises NotImplementedError when the target set is missing an
    appimage or a gemfury target.
    """
    have_gemfury = False
    have_appimage = False
    for t in TARGETS:
        # Clone the definition, as some Target methods called in the body below have side effects
        # that we don't want to bleed across into different schedule types
        t = deepcopy(t)

        if t.app_image:
            have_appimage = True
        if t.container == GEMFURY_TARGET:
            have_gemfury = True

        t.is_tag = is_tag
        # if t.continuous_only and not is_continuous:
        #    continue
        name = namer(t).replace(":", "")
        print(name)
        job, uploader = jobber(t)

        file_name = f".github/workflows/gen_{name}.yml"
        if job.container:
            if t.app_image:
                container = f"container:\n      image: {yaml_scalar(job.container)}\n      options: --privileged"
            else:
                container = f"container: {yaml_scalar(job.container)}"

        else:
            container = ""

        trigger_paths = [file_name]
        trigger_paths += TRIGGER_PATHS
        if "win" in name:
            trigger_paths += TRIGGER_PATHS_WIN
        elif "macos" in name:
            trigger_paths += TRIGGER_PATHS_MAC
        else:
            trigger_paths += TRIGGER_PATHS_UNIX
        if t.app_image:
            trigger_paths += TRIGGER_PATHS_APPIMAGE

        trigger_paths = "- " + "\n      - ".join(yaml_scalar(p) for p in sorted(trigger_paths))
        trigger_with_paths = trigger.replace("@PATHS@", trigger_paths)

        with open(file_name, "w") as f:
            f.write(
                f"""name: {name}
{trigger_with_paths}
jobs:
  build:
    runs-on: {yaml_scalar(job.runs_on)}
    {container}
"""
            )

            t.render_env(f)

            job.render(f, 3)

            # We upload using a native runner as github API access
            # inside a container is really unreliable and can result
            # in broken releases that can't automatically be repaired
            # <https://github.com/cli/cli/issues/4863>
            if uploader:
                f.write(
                    """
  upload:
    runs-on: ubuntu-latest
    needs: build
    if: github.repository == 'wezterm/wezterm'
    permissions:
      contents: write
      pages: write
      id-token: write
"""
                )
                uploader.render(f, 3)

        # Sanity check the yaml, if pyyaml is available
        try:
            yaml = importlib.import_module("yaml")

            with open(file_name) as f:
                yaml.safe_load(f)
        except ImportError:
            pass
    if not have_appimage:
        raise NotImplementedError("no appimage target is present")
    if not have_gemfury:
        raise NotImplementedError("no gemfury target is present")


def generate_pr_actions() -> None:
    """Generate the per-target pull request workflows."""
    generate_actions(
        lambda t: f"{t.name}",
        lambda t: t.pull_request(),
        trigger="""
on:
  pull_request:
    branches:
      - main
    paths:
      @PATHS@
""",
        is_continuous=False,
    )


def continuous_actions() -> None:
    """Generate the per-target scheduled continuous workflows."""
    generate_actions(
        lambda t: f"{t.name}_continuous",
        lambda t: t.continuous(),
        trigger="""
on:
  schedule:
    - cron: "10 3 * * *"
  push:
    branches:
      - main
    paths:
      @PATHS@
""",
        is_continuous=True,
    )


def tag_actions() -> None:
    """Generate the per-target release tag workflows."""
    generate_actions(
        lambda t: f"{t.name}_tag",
        lambda t: t.tag(),
        trigger="""
on:
  push:
    tags:
      - "20*"
""",
        is_continuous=True,
        is_tag=True,
    )


def remove_gen_actions() -> None:
    """Delete every previously generated workflow file."""
    for name in glob.glob(".github/workflows/gen_*.yml"):
        os.remove(name)


if __name__ == "__main__":
    remove_gen_actions()
    generate_pr_actions()
    continuous_actions()
    tag_actions()
