# `cgd`

`cgd` is the official open-source command-line and terminal user interface
for Coragrid's source-linked private-market data infrastructure.

> `cgd` is in early alpha. Coragrid API access is currently granted by request.
> Commands, configuration, and output may change before 1.0.

## Quickstart

The current release is `0.4.0`. Install the latest release from crates.io:

```bash
cargo install cgd --locked
```

`cgd` requires Coragrid's OpenAPI 3.2 contract: resolve and search use HTTP
`QUERY`, with no POST fallback.

Authenticate and launch the terminal interface:

```bash
cgd auth login
cgd tui
```

For automation, provide a scoped key through the environment:

```bash
export CORAGRID_API_KEY="<your-scoped-key>"
cgd auth status
```

Installing `cgd` does not grant Coragrid API access. Visit
[coragrid.com](https://coragrid.com) for access information.

## Release archives

A [GitHub Release](https://github.com/coragrid/cgd/releases) with archives
has one per target: `cgd-vX.Y.Z-<target>.tar.gz` for
`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` and
`aarch64-apple-darwin`, `cgd-vX.Y.Z-x86_64-pc-windows-msvc.zip`, and
`cgd-vX.Y.Z-x86_64-apple-darwin.tar.gz` when that best-effort build
succeeds. Each archive holds the executable, shell completions, license
files and third-party notices. Unix archives also include man pages.
The Linux executables need glibc 2.17 or newer, the macOS executables
macOS 11 or newer. Each archive is built and smoke-tested on its own
platform; that is not a promise of support for the platform.

Check an archive against its checksum and its build provenance:

```bash
sha256sum --check cgd-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz.sha256
gh attestation verify cgd-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz --repo coragrid/cgd
```

On macOS, use `shasum -a 256 --check` for the first command.
`cgd-vX.Y.Z-SHA256SUMS` lists every other asset of the release, and
`cgd-vX.Y.Z-<target>.cdx.json` is the CycloneDX SBOM of a target.
`cgd-vX.Y.Z-release.json` records for each target whether its executable
carries a publisher signature. Until Coragrid's code signing is configured,
they do not: the macOS executables have no Developer ID signature or
notarization (an arm64 executable can carry the linker's ad-hoc signature),
and the Windows executable has no Authenticode signature, so the operating
system may warn before running them.

## Usage

Run `cgd tui` to open the TUI. Press `F1` for its controls, or run `cgd help`
to explore headless commands and output formats.

## Docs

- [Command reference](docs/command-reference.md)
- [Automation examples](docs/automation-examples.md)
- [Man pages](docs/man)
- [Contributing](CONTRIBUTING.md)
- [Security](SECURITY.md)
- [Changelog](CHANGELOG.md)

## Building from source

`cgd` requires Rust 1.89 or newer.

```bash
git clone https://github.com/coragrid/cgd.git
cd cgd
cargo build --locked
```

Run the local checks with:

```bash
cargo fmt --check
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
```

## License

`cgd` is available under the [Apache License 2.0](LICENSE-APACHE) or the
[MIT License](LICENSE-MIT), at your option. These licenses cover the client
source code; access to Coragrid services and data is separate.
