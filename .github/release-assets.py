#!/usr/bin/env python3
"""Release assets of a cgd version tag, for the jobs of release.yml.

release-assets.py signing-decision <policy> <ITEM>=true|false...
    Decide what a sign job does from the workflow's signing policy
    (when-configured or required) and which items of the Environment's
    signing configuration are set: print action=sign or action=pass with
    the reason (GITHUB_OUTPUT lines), or fail.
release-assets.py assemble <artifacts> <release> <version> <commit>
    From the downloaded artifacts (package-<target>/ with the archive and
    its .sha256, sbom/ with the SBOMs and notices of every target) and the
    jobs' outputs in NEEDS (the JSON of the needs context), check every
    file and write into the new directory <release> the archives, their
    .sha256 files, the SBOMs, cgd-vX.Y.Z-release.json and, last,
    cgd-vX.Y.Z-SHA256SUMS. Print the SHA-256 of SHA256SUMS and the JSON
    list of the release's targets (GITHUB_OUTPUT lines); write the summary
    to GITHUB_STEP_SUMMARY when it is set.
release-assets.py check-files <release> <version> <sums-sha256>
release-assets.py check-release <release> <version> <sums-sha256> <repository>
release-assets.py upload <release> <version> <sums-sha256> <repository> <release-id>
    Publish to the GitHub Release of tag vX.Y.Z, with GH_TOKEN, in steps:
    check-files requires SHA256SUMS to have the approved digest, every
    file to match it and the file set to be exactly this version's
    assets; check-release requires the Release to exist, be published and
    carry its tag, and every asset already on it to be one of these files,
    completely uploaded, with the same SHA-256, and prints its ID
    (a GITHUB_OUTPUT line). upload repeats both checks with the Release
    bound to that ID, uploads the missing assets with SHA256SUMS last and
    then requires the Release to hold exactly these files. Before each
    upload and around the final check it rereads the Release by its tag:
    the same ID, published, with the tag, or it stops. Only GET requests
    and asset-creating POST requests are sent: nothing is ever deleted,
    replaced or edited. A refused or unknown upload is settled by
    rereading; an incomplete asset stops the job with its name.
    GitHub cannot create an asset on the condition that the Release is
    unchanged, so an edit of the Release between a reread and the next
    upload can still receive that one asset: nobody edits the Release
    while publish runs.
release-assets.py check-download <directory> <version> <target>
    Check a target's archive, its .sha256, the manifest and SHA256SUMS as
    downloaded from the Release (the manifest against SHA256SUMS first),
    require the manifest to list the target, and print the archive's name
    and its expected publisher signature (GITHUB_OUTPUT lines).

Lines meant for GITHUB_OUTPUT are written as bytes with LF line ends, also
on Windows.
"""

from __future__ import annotations

import hashlib
import http.client
import io
import json
import os
import re
import sys
import tarfile
import urllib.error
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

NAME = "cgd"
# Target triple -> (archive suffix, required). A best-effort target may be
# missing from a release; a required one stops it.
TARGETS = {
    "x86_64-unknown-linux-gnu": (".tar.gz", True),
    "aarch64-unknown-linux-gnu": (".tar.gz", True),
    "aarch64-apple-darwin": (".tar.gz", True),
    "x86_64-apple-darwin": (".tar.gz", False),
    "x86_64-pc-windows-msvc": (".zip", True),
}
POLICIES = ("when-configured", "required")
VERSION = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?")
SHA256 = re.compile(r"[0-9a-f]{64}")
API = os.environ.get("GITHUB_API_URL", "https://api.github.com").rstrip("/")
UPLOADS = "https://uploads.github.com" if API == "https://api.github.com" else API


class Failure(Exception):
    """A check failed; the message says what to do."""


# Names


def archive_name(version: str, target: str) -> str:
    return f"{NAME}-v{version}-{target}{TARGETS[target][0]}"


def sbom_name(version: str, target: str) -> str:
    return f"{NAME}-v{version}-{target}.cdx.json"


def manifest_name(version: str) -> str:
    return f"{NAME}-v{version}-release.json"


def sums_name(version: str) -> str:
    return f"{NAME}-v{version}-SHA256SUMS"


def asset_names(version: str, targets: list[str]) -> list[str]:
    """Every asset of a release with these targets, SHA256SUMS last."""
    names = [manifest_name(version)]
    for target in targets:
        archive = archive_name(version, target)
        names += [archive, f"{archive}.sha256", sbom_name(version, target)]
    return [*sorted(names), sums_name(version)]


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sums_text(files: dict[str, bytes]) -> bytes:
    return "".join(
        f"{sha256(files[name])}  {name}\n" for name in sorted(files)
    ).encode()


def parse_sums(data: bytes, name: str) -> dict[str, str]:
    sums = {}
    for line in data.decode("utf-8").splitlines():
        match = re.fullmatch(r"([0-9a-f]{64})  (\S+)", line)
        if match is None or match[2] in sums:
            raise Failure(f"{name} has a malformed or repeated line: {line!r}")
        sums[match[2]] = match[1]
    return sums


# Signing


def signing_action(policy: str, configured: dict[str, bool]) -> tuple[str, str]:
    """What a sign job does: ("sign" | "pass" | "fail", reason)."""
    if policy not in POLICIES:
        return (
            "fail",
            f"unknown signing policy {policy!r}; use one of {', '.join(POLICIES)}",
        )
    if not configured:
        return "fail", "no signing configuration item was named"
    missing = sorted(item for item, present in configured.items() if not present)
    if not missing:
        return "sign", "the signing configuration is complete"
    if len(missing) < len(configured):
        return (
            "fail",
            f"the signing configuration is incomplete; missing {', '.join(missing)}",
        )
    if policy == "required":
        return (
            "fail",
            "the signing policy is required, and no signing configuration is set",
        )
    return (
        "pass",
        "no publisher signing configuration was set when this release was built",
    )


def signing_decision(policy: str, items: list[str]) -> str:
    configured = {}
    for item in items:
        name, _, value = item.partition("=")
        if value not in ("true", "false") or not name or name in configured:
            raise Failure(f"expected one NAME=true|false per item, got {item!r}")
        configured[name] = value == "true"
    action, reason = signing_action(policy, configured)
    if action == "fail":
        raise Failure(reason)
    return f"action={action}\nreason={reason}\n"


# Assembly


def member(archive: str, data: bytes, path: str) -> bytes:
    """The bytes of one regular file of an archive."""
    try:
        if archive.endswith(".zip"):
            with zipfile.ZipFile(io.BytesIO(data)) as members:
                return members.read(path)
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as members:
            found = members.getmember(path)
            if found.isreg():
                return members.extractfile(found).read()
    except KeyError:
        pass
    raise Failure(f"{archive} has no regular file {path}")


def job_output(needs: dict, job: str, key: str) -> str:
    value = needs.get(job, {}).get("outputs", {}).get(key, "")
    if not value:
        raise Failure(f"the job {job} has no output {key}")
    return value


def target_facts(needs: dict, target: str) -> tuple[str, dict, dict]:
    """The executable's SHA-256, its runtime facts and its publisher signature."""
    runtime = json.loads(job_output(needs, "build", f"runtime-{target}"))
    if target.endswith("-linux-gnu"):
        executable = job_output(needs, "build", f"sha256-{target}")
        signature = {
            "state": "none",
            "reason": "Linux executables are not publisher-signed",
        }
    else:
        job = "sign-windows" if target.endswith("-windows-msvc") else "sign-macos"
        executable = job_output(needs, job, f"sha256-{target}")
        signature = json.loads(job_output(needs, job, f"signature-{target}"))
        if signature.get("state") == "none":
            if not signature.get("reason"):
                raise Failure(
                    f"{target}: an executable without a publisher signature needs the reason"
                )
        elif signature.get("state") != "signed" or not signature.get("signer"):
            raise Failure(f"{target}: unknown publisher signature record {signature}")
    if not SHA256.fullmatch(executable):
        raise Failure(f"{target}: the executable SHA-256 {executable!r} is malformed")
    return executable, runtime, signature


def assemble(
    artifacts: Path, release: Path, version: str, commit: str, needs: dict
) -> tuple[str, str]:
    """Write the release directory; return the SHA-256 of SHA256SUMS and the
    step summary."""
    if not VERSION.fullmatch(version) or not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise Failure(f"malformed version {version!r} or commit {commit!r}")
    expected_dirs = {"sbom", *(f"package-{target}" for target in TARGETS)}
    unknown = sorted(
        entry.name for entry in artifacts.iterdir() if entry.name not in expected_dirs
    )
    if unknown:
        raise Failure(f"unexpected artifacts: {', '.join(unknown)}")
    sbom_dir = artifacts / "sbom"
    sbom_files = {f"THIRD-PARTY-LICENSES-{t}.txt" for t in TARGETS} | {
        sbom_name(version, t) for t in TARGETS
    }
    found = {entry.name for entry in sbom_dir.iterdir()} if sbom_dir.is_dir() else set()
    if found != sbom_files:
        raise Failure(f"sbom holds {sorted(found)}, expected {sorted(sbom_files)}")

    files: dict[str, bytes] = {}
    manifest: dict = {
        "name": NAME,
        "version": version,
        "tag": f"v{version}",
        "commit": commit,
        "targets": {},
    }
    rows = []
    for target in TARGETS:
        directory = artifacts / f"package-{target}"
        archive = archive_name(version, target)
        if not directory.is_dir():
            if TARGETS[target][1]:
                raise Failure(
                    f"the required target {target} has no package; nothing is uploaded"
                )
            continue
        present = sorted(entry.name for entry in directory.iterdir())
        if present != sorted([archive, f"{archive}.sha256"]):
            raise Failure(
                f"package-{target} holds {present}, expected {archive} and its .sha256"
            )
        data = (directory / archive).read_bytes()
        sidecar = (directory / f"{archive}.sha256").read_bytes()
        if sidecar != f"{sha256(data)}  {archive}\n".encode():
            raise Failure(f"{archive} does not match its .sha256")
        executable, runtime, signature = target_facts(needs, target)
        binary = "cgd.exe" if archive.endswith(".zip") else "cgd"
        base = archive.removesuffix(TARGETS[target][0])
        if sha256(member(archive, data, f"{base}/{binary}")) != executable:
            raise Failure(
                f"{archive} does not hold the approved executable {executable}"
            )
        notices = (sbom_dir / f"THIRD-PARTY-LICENSES-{target}.txt").read_bytes()
        if member(archive, data, f"{base}/THIRD-PARTY-LICENSES.txt") != notices:
            raise Failure(f"{archive} does not hold the checked third-party notices")
        files[archive] = data
        files[f"{archive}.sha256"] = sidecar
        files[sbom_name(version, target)] = (
            sbom_dir / sbom_name(version, target)
        ).read_bytes()
        manifest["targets"][target] = {
            "archive": archive,
            "sha256": sha256(data),
            "size": len(data),
            "executable_sha256": executable,
            "sbom": sbom_name(version, target),
            "code_signature": signature,
            "runtime": runtime,
        }
        rows.append((target, archive, len(data), sha256(data), signature))

    files[manifest_name(version)] = (
        json.dumps(manifest, indent=2, sort_keys=True) + "\n"
    ).encode()
    sums = sums_text(files)
    release.mkdir()
    for name in asset_names(version, list(manifest["targets"])):
        (release / name).write_bytes(
            sums if name == sums_name(version) else files[name]
        )
    return sha256(sums), summary(version, commit, rows, files, sums)


def signature_words(target: str, signature: dict) -> str:
    if signature["state"] == "signed":
        return f"signed: {signature['signer']}"
    if target.endswith("-linux-gnu"):
        return "none (Linux)"
    return f"**NONE, NOT PUBLISHER-SIGNED**: {signature['reason']}"


def summary(
    version: str, commit: str, rows: list, files: dict[str, bytes], sums: bytes
) -> str:
    unsigned = [
        target
        for target, *_, signature in rows
        if signature["state"] != "signed" and not target.endswith("-linux-gnu")
    ]
    missing = [target for target in TARGETS if target not in [row[0] for row in rows]]
    lines = [f"## cgd {version} release assets", "", f"- Commit: `{commit}`"]
    if unsigned:
        lines += [
            "",
            f"> [!WARNING]\n> **These executables carry no publisher signature: {', '.join(unsigned)}.** "
            "For a listed macOS target, this means no Developer ID signature or notarization; "
            "an arm64 binary can carry the linker's ad-hoc signature. For a listed Windows "
            "target, this means no Authenticode signature. Approving `publish` uploads them as "
            "they are. A published release is never re-signed.",
        ]
    if missing:
        lines += [
            "",
            f"> [!NOTE]\n> Best-effort targets without assets: {', '.join(missing)}.",
        ]
    lines += [
        "",
        "| Target | Asset | Bytes | SHA-256 | Publisher signature |",
        "| --- | --- | --- | --- | --- |",
    ]
    for target, archive, size, digest, signature in rows:
        lines.append(
            f"| {target} | `{archive}` | {size} | `{digest}` | {signature_words(target, signature)} |"
        )
    for name in sorted(files):
        if not any(name == row[1] for row in rows):
            lines.append(
                f"| | `{name}` | {len(files[name])} | `{sha256(files[name])}` | |"
            )
    lines.append(f"| | `{sums_name(version)}` | {len(sums)} | `{sha256(sums)}` | |")
    return "\n".join(lines) + "\n"


# Publication


def check_files(
    release: Path, version: str, sums_digest: str
) -> tuple[dict[str, bytes], list[str]]:
    """The assembled files, checked against the approved SHA256SUMS digest,
    and the asset names in upload order."""
    sums_file = release / sums_name(version)
    if not sums_file.is_file() or sha256(sums_file.read_bytes()) != sums_digest:
        raise Failure(f"{sums_file.name} is missing or not the approved {sums_digest}")
    sums = parse_sums(sums_file.read_bytes(), sums_file.name)
    manifest = json.loads(
        (release / manifest_name(version)).read_text(encoding="utf-8")
    )
    targets = list(manifest.get("targets", {}))
    if manifest.get("version") != version or not set(targets) <= set(TARGETS):
        raise Failure(f"{manifest_name(version)} is not a manifest of cgd {version}")
    missing = [
        target
        for target, (_, required) in TARGETS.items()
        if required and target not in targets
    ]
    if missing:
        raise Failure(f"the release lacks the required targets {', '.join(missing)}")
    names = asset_names(version, [target for target in TARGETS if target in targets])
    present = sorted(entry.name for entry in release.iterdir())
    if present != sorted(names) or sorted(sums) != sorted(names[:-1]):
        raise Failure(
            f"the assembled files are {present} and SHA256SUMS lists {sorted(sums)}; "
            f"expected {sorted(names)}"
        )
    files = {name: (release / name).read_bytes() for name in names}
    for name, digest in sums.items():
        if sha256(files[name]) != digest:
            raise Failure(f"{name} does not match {sums_file.name}")
    return files, names


class Transport:
    """HTTPS requests to the GitHub API with the token of GH_TOKEN."""

    def __init__(self) -> None:
        self.token = os.environ.get("GH_TOKEN", "")
        if not self.token:
            raise Failure("GH_TOKEN is not set")

    def request(
        self, method: str, url: str, body: bytes | None = None
    ) -> tuple[int, object]:
        headers = {
            "Accept": "application/vnd.github+json",
            "Authorization": f"Bearer {self.token}",
            "X-GitHub-Api-Version": "2022-11-28",
            "User-Agent": "cgd release workflow",
        }
        if body is not None:
            headers["Content-Type"] = "application/octet-stream"
        request = urllib.request.Request(url, data=body, method=method, headers=headers)
        try:
            with urllib.request.urlopen(request, timeout=300) as response:
                return response.status, json.loads(response.read() or b"null")
        except urllib.error.HTTPError as error:
            return error.code, None


class Release:
    """The GitHub Release of one tag, read and extended through `transport`.

    The first read binds the Release ID (or the given one) to the tag;
    `check` rereads the Release by its tag and stops unless it is still that
    Release, published and carrying the tag."""

    def __init__(
        self, transport, repository: str, version: str, bound: int | None = None
    ) -> None:
        if not re.fullmatch(r"[A-Za-z0-9-]+/[A-Za-z0-9._-]+", repository):
            raise Failure(f"malformed repository {repository!r}")
        self.transport = transport
        self.repository = repository
        self.tag = f"v{version}"
        self.id = bound
        self.id = self.check()

    def check(self) -> int:
        status, release = self.get(f"/repos/{self.repository}/releases/tags/{self.tag}")
        if status != 200 or not isinstance(release, dict):
            raise Failure(
                f"{self.repository} has no published Release of {self.tag} (HTTP {status})"
            )
        if release.get("draft") is not False or release.get("tag_name") != self.tag:
            raise Failure(
                f"the Release of {self.tag} is a draft or carries another tag"
            )
        if self.id is not None and release.get("id") != self.id:
            raise Failure(
                f"the Release of {self.tag} is now {release.get('id')}, not the checked "
                f"Release {self.id}; nothing more is uploaded"
            )
        return release["id"]

    def get(self, path: str) -> tuple[int, object]:
        return self.transport.request("GET", f"{API}{path}")

    def assets(self) -> dict[str, dict]:
        found: dict[str, dict] = {}
        page = 1
        while True:
            status, listing = self.get(
                f"/repos/{self.repository}/releases/{self.id}/assets?per_page=100&page={page}"
            )
            if status != 200 or not isinstance(listing, list):
                raise Failure(
                    f"cannot list the assets of the Release of {self.tag} (HTTP {status})"
                )
            for asset in listing:
                found[asset["name"]] = asset
            if len(listing) < 100:
                return found
            page += 1

    def upload(self, name: str, data: bytes) -> tuple[int, object]:
        query = urllib.parse.urlencode({"name": name})
        url = f"{UPLOADS}/repos/{self.repository}/releases/{self.id}/assets?{query}"
        try:
            return self.transport.request("POST", url, data)
        except (OSError, http.client.HTTPException, ValueError) as error:
            # No usable answer, such as a broken connection, a truncated or
            # undecodable reply: the outcome is unknown.
            return 0, repr(error)


def asset_problem(asset: dict, data: bytes) -> str | None:
    """Why an asset on the Release is not the local file, or None."""
    if asset.get("state") != "uploaded":
        return f"is incomplete (state {asset.get('state')!r}); remove it by hand on the Release, then re-run this job"
    if (
        asset.get("size") != len(data)
        or asset.get("digest") != f"sha256:{sha256(data)}"
    ):
        return (
            f"differs from the assembled file ({asset.get('size')} bytes, {asset.get('digest')}); "
            "a published asset is never replaced"
        )
    return None


def compare(release: Release, files: dict[str, bytes]) -> list[str]:
    """The asset names still to upload; stop on any other asset."""
    existing = release.assets()
    for name, asset in sorted(existing.items()):
        if name not in files:
            raise Failure(
                f"the Release of {release.tag} has the unexpected asset {name}"
            )
        problem = asset_problem(asset, files[name])
        if problem:
            raise Failure(f"the asset {name} {problem}")
    return [name for name in files if name not in existing]


def check_release(
    release_dir: Path,
    version: str,
    sums_digest: str,
    repository: str,
    transport,
    bound: int | None = None,
) -> tuple[Release, dict[str, bytes], list[str]]:
    """The Release, the files in upload order and the names still to upload."""
    files, names = check_files(release_dir, version, sums_digest)
    release = Release(transport, repository, version, bound)
    ordered = {name: files[name] for name in names}
    return release, ordered, compare(release, ordered)


def upload(
    release_dir: Path,
    version: str,
    sums_digest: str,
    repository: str,
    transport,
    bound: int,
) -> list[str]:
    """Upload the missing assets in order, SHA256SUMS last, to the Release
    checked before the attestation; return their names."""
    release, ordered, missing = check_release(
        release_dir, version, sums_digest, repository, transport, bound
    )
    for name in missing:
        release.check()
        status, asset = release.upload(name, ordered[name])
        if (
            status == 201
            and isinstance(asset, dict)
            and asset.get("name") == name
            and asset_problem(asset, ordered[name]) is None
        ):
            print(f"Uploaded {name}")
            continue
        # Refused or unknown: the reread decides, nothing is deleted.
        found = release.assets().get(name)
        if found is None:
            raise Failure(
                f"the upload of {name} failed (HTTP {status}) and the Release does not have it; "
                "re-run this job"
            )
        problem = asset_problem(found, ordered[name])
        if problem:
            raise Failure(
                f"the upload of {name} answered HTTP {status}, and the asset {problem}"
            )
        print(f"Uploaded {name} (confirmed by rereading after HTTP {status})")
    release.check()
    final = release.assets()
    release.check()
    if sorted(final) != sorted(ordered):
        raise Failure(f"the Release has {sorted(final)}, expected {sorted(ordered)}")
    for name, asset in final.items():
        problem = asset_problem(asset, ordered[name])
        if problem:
            raise Failure(f"after the upload, the asset {name} {problem}")
    return missing


# Verification of downloaded assets


def check_download(directory: Path, version: str, target: str) -> str:
    """Check the downloaded assets of a target that assemble listed."""
    if target not in TARGETS:
        raise Failure(f"unknown target {target}")
    sums_file = directory / sums_name(version)
    sums = parse_sums(sums_file.read_bytes(), sums_file.name)
    manifest_file = directory / manifest_name(version)
    if sums.get(manifest_file.name) != sha256(manifest_file.read_bytes()):
        raise Failure(f"{manifest_file.name} does not match {sums_file.name}")
    manifest = json.loads(manifest_file.read_bytes())
    if manifest.get("version") != version or manifest.get("tag") != f"v{version}":
        raise Failure(f"{manifest_file.name} is not the manifest of cgd {version}")
    facts = manifest.get("targets", {}).get(target)
    if facts is None:
        raise Failure(f"the manifest does not list {target}, which assemble listed")
    archive = archive_name(version, target)
    for name in (archive, f"{archive}.sha256"):
        if sums.get(name) != sha256((directory / name).read_bytes()):
            raise Failure(f"{name} does not match {sums_file.name}")
    data = (directory / archive).read_bytes()
    if (
        directory / f"{archive}.sha256"
    ).read_bytes() != f"{sha256(data)}  {archive}\n".encode():
        raise Failure(f"{archive} does not match its .sha256")
    if facts.get("archive") != archive or facts.get("sha256") != sha256(data):
        raise Failure(f"the manifest does not describe {archive}")
    signature = facts["code_signature"]
    return (
        f"archive={archive}\nsignature={signature['state']}\n"
        f"signer={signature.get('signer', '')}\nteam={signature.get('team', '')}\n"
    )


def emit(text: str) -> None:
    """Write GITHUB_OUTPUT lines as bytes, so Windows adds no carriage return."""
    sys.stdout.flush()
    sys.stdout.buffer.write(text.encode())
    sys.stdout.buffer.flush()


def main(argv: list[str]) -> None:
    command, arguments = (argv[0], argv[1:]) if argv else ("", [])
    if command == "signing-decision" and len(arguments) >= 2:
        emit(signing_decision(arguments[0], arguments[1:]))
    elif command == "assemble" and len(arguments) == 4:
        needs = json.loads(os.environ.get("NEEDS", "{}"))
        digest, text = assemble(
            Path(arguments[0]), Path(arguments[1]), arguments[2], arguments[3], needs
        )
        if os.environ.get("GITHUB_STEP_SUMMARY"):
            with open(
                os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8"
            ) as handle:
                handle.write(text)
        manifest = json.loads(
            (Path(arguments[1]) / manifest_name(arguments[2])).read_bytes()
        )
        targets = json.dumps(list(manifest["targets"]), separators=(",", ":"))
        emit(f"sha256sums={digest}\ntargets={targets}\n")
    elif command == "check-files" and len(arguments) == 3:
        _, names = check_files(Path(arguments[0]), arguments[1], arguments[2])
        print(f"The {len(names)} assembled files match the approved SHA256SUMS")
    elif command == "check-release" and len(arguments) == 4:
        release, _, missing = check_release(
            Path(arguments[0]), *arguments[1:], Transport()
        )
        print(
            f"The Release {release.id} has no conflicting asset; {len(missing)} to upload: "
            f"{', '.join(missing)}",
            file=sys.stderr,
        )
        emit(f"release-id={release.id}\n")
    elif command == "upload" and len(arguments) == 5 and arguments[4].isdigit():
        upload(Path(arguments[0]), *arguments[1:4], Transport(), int(arguments[4]))
    elif command == "check-download" and len(arguments) == 3:
        emit(check_download(Path(arguments[0]), arguments[1], arguments[2]))
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except Failure as error:
        sys.exit(f"release-assets.py: {error}")
