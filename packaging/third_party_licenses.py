#!/usr/bin/env python3
"""Third-party license notices of a cgd executable.

    third_party_licenses.py extract <package-root> <directory>
        Package the source of <package-root> with `cargo package --locked
        --no-verify`, extract the archive into the new or empty <directory>
        and print the extracted package directory. Cargo refuses uncommitted
        changes to packaged files of a Git checkout; CGD_SBOM_ALLOW_DIRTY=1
        allows them for output that is not release evidence.
    third_party_licenses.py notices <source> <target> <output> [--sbom FILE]
        Write the notices of the executable built for <target> from the
        extracted source package <source>, with its own Cargo.lock: the
        humantime notice that cgd's own source carries, then every package of
        the target-filtered normal and build dependency graph reported by
        Cargo metadata for the locked source package (it can include
        packages that Cargo did not compile for this executable), with its
        name, version, SPDX expression, source and the verbatim text of every
        license, copying and notice file of the package at any depth (also
        those of vendored code), each labelled with its path in the package.
        A package without such a file in its root stops the generation unless
        FALLBACKS below supplies its text. With --sbom, also fail unless the
        packages are exactly the components of that CycloneDX SBOM (name and
        version).

The output depends only on the source package and the registry archives:
the same bytes on every OS and on every run. Python 3.9 or newer and Cargo.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import tarfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
HUMANTIME_NOTICE = HERE / "humantime-notice.txt"
# Reviewed license texts for packages of the graph that ship no license,
# copying or notice file in their root, by exact name and version. The
# generation refuses such a package without an entry; add one only after
# reading the package's licensing:
#   ("example", "1.2.3"): {
#       "copyright": "Copyright (c) 2024 The example developers",
#       "text": "(the complete license text the package is distributed under)",
#       "reason": "where the text and the copyright line come from",
#   },
# No package needs an entry so far.
FALLBACKS: dict[tuple[str, str], dict[str, str]] = {}
CRATES_IO = (
    "registry+https://github.com/rust-lang/crates.io-index",
    "sparse+https://index.crates.io/",
)
LICENSE_FILE = re.compile(r"(licen[cs]e|copying|notice|copyright|unlicense)", re.I)
RULE = "=" * 79


class Failure(Exception):
    """The notices cannot be generated; the message says why."""


def cargo(*args: str) -> bytes:
    result = subprocess.run(["cargo", *args], capture_output=True, check=False)
    if result.returncode != 0:
        message = result.stderr.decode("utf-8", "replace").strip()
        raise Failure(f"cargo {' '.join(args)}: {message}")
    return result.stdout


def extract(package_root: Path, directory: Path) -> Path:
    """Package the source and extract the archive; return the package directory."""
    manifest = str(package_root / "Cargo.toml")
    metadata = json.loads(
        cargo(
            "metadata",
            "--locked",
            "--no-deps",
            "--format-version",
            "1",
            "--manifest-path",
            manifest,
        )
    )
    version = next(p["version"] for p in metadata["packages"] if p["name"] == "cgd")
    archive = Path(metadata["target_directory"]) / "package" / f"cgd-{version}.crate"
    if directory.exists() and any(directory.iterdir()):
        raise Failure(f"{directory} is not empty")
    dirty = ["--allow-dirty"] if os.environ.get("CGD_SBOM_ALLOW_DIRTY") == "1" else []
    archive.unlink(missing_ok=True)
    cargo("package", "--locked", "--no-verify", *dirty, "--manifest-path", manifest)
    directory.mkdir(parents=True, exist_ok=True)
    with tarfile.open(archive, "r:gz") as members:
        for member in members.getmembers():
            parts = member.name.split("/")
            if (
                not (member.isfile() or member.isdir())
                or member.name.startswith("/")
                or ".." in parts
            ):
                raise Failure(
                    f"{archive.name} holds an unexpected member {member.name!r}"
                )
        # The data filter exists from Python 3.12 and in security releases of 3.9 to 3.11.
        if hasattr(tarfile, "data_filter"):
            members.extractall(directory, filter="data")
        else:
            members.extractall(directory)
    return directory / f"cgd-{version}"


def graph(source: Path, target: str) -> tuple[str, list[dict]]:
    """The version of cgd and the packages its executable for the target is
    built from, sorted by name and version."""
    metadata = json.loads(
        cargo(
            "metadata",
            "--locked",
            "--format-version",
            "1",
            "--filter-platform",
            target,
            "--manifest-path",
            str(source / "Cargo.toml"),
        )
    )
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    root = metadata["resolve"]["root"]
    seen: set[str] = set()
    pending = [root]
    while pending:
        for dependency in nodes[pending.pop()]["deps"]:
            kinds = {kind["kind"] for kind in dependency["dep_kinds"]}
            if kinds & {None, "build"} and dependency["pkg"] not in seen:
                seen.add(dependency["pkg"])
                pending.append(dependency["pkg"])
    found = sorted(
        (packages[package_id] for package_id in seen),
        key=lambda package: (package["name"], package["version"]),
    )
    return packages[root]["version"], found


def text(data: bytes, where: str) -> bytes:
    try:
        data.decode("utf-8")
    except UnicodeDecodeError as error:
        raise Failure(f"{where} is not UTF-8 text: {error}") from None
    return data if data.endswith(b"\n") else data + b"\n"


def license_files(root: Path) -> list[str]:
    """The paths, relative to the package root and with `/`, of the package's
    license, copying and notice files at every depth (not Rust sources such
    as `license.rs`): the root's first, then by path."""
    found = []
    for directory, subdirectories, files in os.walk(root):
        subdirectories.sort()
        for file in files:
            path = Path(directory, file)
            if (
                LICENSE_FILE.match(file)
                and not file.endswith(".rs")
                and path.is_file()
                and not path.is_symlink()
            ):
                found.append(path.relative_to(root).as_posix())
    return sorted(found, key=lambda relative: (relative.count("/"), relative))


def package_notice(package: dict) -> bytes:
    name, version = package["name"], package["version"]
    if package["source"] not in CRATES_IO:
        raise Failure(
            f"{name} {version} does not come from crates.io: {package['source']}"
        )
    lines = [
        RULE,
        f"{name} {version}",
        f"License: {package['license'] or 'not stated in the manifest; see the text below'}",
        f"Source: https://crates.io/crates/{name}/{version}",
    ]
    if package.get("repository"):
        lines.append(f"Repository: {package['repository']}")
    lines += [RULE, ""]
    out = "\n".join(lines).encode() + b"\n"
    root = Path(package["manifest_path"]).parent
    files = license_files(root)
    for file in files:
        out += f"--- {file} ---\n".encode() + text(
            (root / file).read_bytes(), f"{name} {version} {file}"
        )
        out += b"\n"
    if not any("/" not in file for file in files):
        entry = FALLBACKS.get((name, version))
        if entry is None:
            raise Failure(
                f"{name} {version} has no license, copying or notice file in its root; "
                "add its reviewed text to FALLBACKS in third_party_licenses.py"
            )
        if set(entry) != {"copyright", "text", "reason"}:
            raise Failure(
                f"the FALLBACKS entry of {name} {version} needs exactly copyright, text and reason"
            )
        out += (
            f"--- from the reviewed FALLBACKS table: {entry['reason']} ---\n".encode()
        )
        out += text(f"{entry['copyright']}\n\n{entry['text']}".encode(), "FALLBACKS")
        out += b"\n"
    return out


def notices(source: Path, target: str) -> tuple[bytes, list[dict]]:
    version, packages = graph(source, target)
    out = "\n".join(
        [
            f"cgd {version} for {target}: third-party licenses and notices",
            "",
            "cgd is licensed under MIT OR Apache-2.0 (LICENSE-MIT, LICENSE-APACHE).",
            "This file holds the licenses and notices of third-party material: first",
            "the material in cgd's own source, then each Rust package of the",
            "target-filtered normal and build dependency graph reported by Cargo",
            "metadata for the locked source package. It can include packages that",
            "Cargo did not compile for this executable. Each package's license,",
            "copying and notice files follow it, also those of code it vendors,",
            "labelled with their path in the package. The licenses of the Rust",
            "standard library and its dependencies are in",
            "THIRD-PARTY-LICENSES-rust.html.",
            "",
            RULE,
            "humantime 2.4.0, in cgd's own source",
            "License: MIT OR Apache-2.0, used under MIT",
            "Source: https://crates.io/crates/humantime/2.4.0",
            RULE,
            "",
            "The timeout parser in src/config.rs uses the unit spellings of humantime",
            "2.4.0 (src/duration.rs, impl FromStr for Unit), their order and its unit",
            "conversions. cgd implements the parsing itself.",
            "",
            "",
        ]
    ).encode()
    # A Windows checkout may have converted the line endings of this file.
    notice = HUMANTIME_NOTICE.read_bytes().replace(b"\r\n", b"\n")
    out += text(notice, HUMANTIME_NOTICE.name) + b"\n"
    for package in packages:
        out += package_notice(package)
    return out, packages


def compare_with_sbom(packages: list[dict], sbom_path: Path) -> None:
    sbom = json.loads(sbom_path.read_text(encoding="utf-8"))
    components = {(c["name"], c["version"]) for c in sbom.get("components", [])}
    listed = {(p["name"], p["version"]) for p in packages}
    missing, extra = sorted(components - listed), sorted(listed - components)
    if missing or extra:
        raise Failure(
            f"the notices and {sbom_path.name} list different packages; "
            f"only in the SBOM: {missing or 'none'}; only in the notices: {extra or 'none'}"
        )


def main(argv: list[str]) -> None:
    if len(argv) == 3 and argv[0] == "extract":
        print(extract(Path(argv[1]).resolve(), Path(argv[2])))
    elif (
        len(argv) in (4, 6)
        and argv[0] == "notices"
        and (len(argv) == 4 or argv[4] == "--sbom")
    ):
        output, packages = notices(Path(argv[1]), argv[2])
        if len(argv) == 6:
            compare_with_sbom(packages, Path(argv[5]))
        Path(argv[3]).write_bytes(output)
        print(f"Wrote the notices of {len(packages)} packages for {argv[2]}: {argv[3]}")
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except Failure as error:
        sys.exit(f"third_party_licenses.py: {error}")
