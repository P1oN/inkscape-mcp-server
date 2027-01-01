# Download a GitHub build for Apple Silicon

Open [GitHub Releases](https://github.com/P1oN/inkscape-mcp-server/releases)
and download **Inkscape-MCP-Manager.dmg** and **Inkscape-MCP-Manager.dmg.sha256**
from the newest signed prerelease. Before opening the disk image, run this
command in the folder containing both files.

```sh
shasum -a 256 -c Inkscape-MCP-Manager.dmg.sha256
```

Continue only if the command reports `Inkscape-MCP-Manager.dmg: OK`.
The Manager includes an offline runtime for Apple Silicon macOS 15+ with
Inkscape 1.4+. Open the Manager, select clients and a workspace, review
installation, then reconnect clients.

If the older v0.1.8 Manager reports `managed path is writable by other users`
in `/Applications`, quit it and open a user-owned copy in `~/Applications`.
See the [v0.1.8 workaround](macos-manager-distribution.md).

Use the evidence attached to the selected release to check its build and signing
identity. The [v0.1.7 verification record](../history/reports/v0.1.7-signed-release.md)
documents an earlier build.
Browser-quarantined installation on another Mac remains an outstanding acceptance gate.
Source and component archives are advanced downloads; the commands below describe
historical archive installation and CI artifacts.

[Release v0.1.2](https://github.com/P1oN/inkscape-mcp-server/releases/tag/v0.1.2)
contains `inkscape-mcp-macos-arm64.tar.gz` (ready runtime) and
`inkscape-mcp-source-bootstrap.tar.gz` (source installer), each with a `.sha256` file.
Both include the current installation/client/skill management, five Rust executables,
reviewed live tools and vector-quality guards. This remains a prerelease for Apple Silicon
macOS 15+ with Inkscape 1.4+; Intel/Linux/Windows and clean-machine/native artist acceptance
retain their separate scope.

For the ready runtime, download its archive and checksum into one directory:

```sh
shasum -a 256 -c inkscape-mcp-macos-arm64.tar.gz.sha256
tar -xzf inkscape-mcp-macos-arm64.tar.gz
cd inkscape-mcp-macos-arm64
./setup.sh --install-skill codex --connect-client codex
./run-mcp.sh --doctor
```

Use `claude` for an installed Claude Code CLI. Keep the extracted directory in a permanent
location; the client registers its absolute launcher. No compiler, Python or Homebrew is
needed for the ready runtime. For the source archive:

```sh
shasum -a 256 -c inkscape-mcp-source-bootstrap.tar.gz.sha256
tar -xzf inkscape-mcp-source-bootstrap.tar.gz
cd inkscape-mcp-source-bootstrap
./setup.sh --install-skill codex --connect-client codex
./run-mcp.sh --doctor
```

Source setup builds automatically and prepares missing pinned build inputs privately.
Apple Command Line Tools are required; complete Apple's installation dialog if absent.
`--rebuild` explicitly repeats preparation/build, while `--local-tools` uses existing tools
and cached inputs offline. See [source prerequisites](local-bootstrap.md).

Inspect `./setup.sh --version` for actual compiled revision/build identity; a distribution
tag does not replace those fields. Ready-package setup defaults to saving configuration;
`--connect-client` checks/registers the client and `--check` runs diagnostics. Startup and
reconnect never launch Inkscape GUI. The release does not change your configured runtime
until you install/select it and reconnect.

Historical [v0.1.1](https://github.com/P1oN/inkscape-mcp-server/releases/tag/v0.1.1)
is a source preview requiring `./setup.sh --bootstrap`; it retained private Python and lacks
current client/skill management. Historical [v0.1.0](https://github.com/P1oN/inkscape-mcp-server/releases/tag/v0.1.0)
contains its original ready package. These archives and their acceptance evidence remain unchanged.

The [Rust checks and native packages workflow](https://github.com/P1oN/inkscape-mcp-server/actions/workflows/rust-migration.yml)
automatically builds **macOS arm64 (M chips)** after every push to `main` and for
pull requests. It can also be started manually with **Run workflow → macos-arm64**.
Manual `all-posix` additionally selects the prepared Intel Mac and Linux jobs; their
existence does not prove compatibility before they have passed on their own runners.

Open a successful run and download **Artifacts → inkscape-mcp-macos-arm64**. Unzip the
artifact: it contains `inkscape-mcp-macos-arm64.tar.gz` and its `.sha256` file. With both
files in the same directory:

```sh
shasum -a 256 -c inkscape-mcp-macos-arm64.tar.gz.sha256
tar -xzf inkscape-mcp-macos-arm64.tar.gz
cd inkscape-mcp-macos-arm64
./setup.sh
./run-mcp.sh --doctor
```

For ready packages using the updated launcher, setup without build/client options saves
private configuration; diagnostics are explicit with `./setup.sh --check` or `./run-mcp.sh --doctor`. Source rebuilding
with installed tools/cached dependencies is explicit with `./setup.sh --local-tools`.
Fresh current source checkouts automatically prepare tools and build with `./setup.sh`.
The historical v0.1.0 archive still runs doctor during setup; use its included instructions.

Install Inkscape first. Published v0.1.2 packages include five Rust executables,
prebuilt bridge, D-Bus dependencies and matching debug symbols. Users do not install a
compiler, Python, uv/pip or Homebrew. Current packages can register a client with `--connect-client codex|claude`;
older assets require manual configuration of the absolute `run-mcp.sh` path. Setup can save an optional Sentry DSN/environment privately; CI receives
no DSN or management token, and local settings are not packaged.

Downloadable installable artifacts are uploaded only after all required checks succeed.
A separate `build-evidence-aarch64-apple-darwin` artifact retains diagnostic results even
when a run fails. Successful packages have a 30-day retention period; rerun the workflow
if a download expires. Actions artifacts are separate from the published Release assets above and are not
Git-tracked binaries. A GitHub login may be required to download an Actions artifact.

The Apple Silicon job runs on `macos-15`, verifies the native compiler architecture,
uses Cargo.lock and pinned Rust/private runtime dependencies, and checks Rust, helpers,
exact MCP discovery, security/transactions, hidden DSN setup, doctor, real CLI rendering
and cold/warm installs from the archive. It also exercises the source setup recipe.
CI does **not** perform native GUI Undo/Redo acceptance. Libraries are built on the CI
runner; older OS/foreign ABI compatibility is not inferred. macOS packages use ad-hoc
signing; Developer ID/notarization is not supplied. Existing local native evidence remains
scoped to its recorded binary, and no macOS security setting is bypassed.

## Publishing a new distribution

The `Publish verified release` workflow is dispatched from `main` with a new tag, a successful
`main` push run ID of `Rust checks and native packages`, and the prerelease choice. It downloads
the existing `inkscape-mcp-macos-arm64` artifact, verifies both archive checksums and their exact
source revision, and publishes ready/source archives with `RELEASE-METADATA.json`. No archive
code is executed and no binaries are rebuilt during publication. Older CI artifacts lacking the
source archive cannot be published with this workflow; run current main CI first.

A draft is created first, all ten current assets are uploaded, then publication makes the new release
immutable. On publication failure, inspect the retained draft before retrying; the workflow refuses
an existing tag/release rather than replacing it. Existing historical releases remain unchanged.
Release tags matching `v*` cannot be force-updated or deleted. Distribution tags remain separate
from the runtime crate version. Choose a new distribution tag for each set of release assets.

The native workflow runs on every PR and main push so required checks never wait forever because
of path filters. `Quick Rust checks` performs syntax, fmt/Clippy, tooling and release-guard tests
before `Native candidate (aarch64-apple-darwin)` starts runtime/package acceptance. Both checks
are required by the main ruleset, which also requires a PR, resolved review threads, and current
base-branch validation. Required approving reviews remain zero for the current solo maintainer;
there is no administrator bypass. Dependabot opens weekly Cargo and Actions updates through this
same PR/CI process. Issues use structured bug/feature forms; security reports remain private.

Current sources also support [independent instructions/runtime updates](independent-updates.md) through a
permanent native launcher and macOS management app. Opt in once with
`./setup.sh --independent-updates`; published v0.1.2 archives retain their original behavior.

## Signed Manager publication

The four-stage workflow in `.github/workflows/signed-release.yml` validates exact successful
main CI artifacts, transforms them under protected `release-signing`, verifies final native
package/installer/distinct-update receipts without credentials, and publishes exact assets
under protected `release-publication`. The checkout used for packaging is the candidate
revision. Pinned Actions, explicit ephemeral keychain cleanup, Accepted tickets and remote
asset digest/count checks gate publication. A failed existing draft requires explicit
inspection/recovery; it is never overwritten. Legacy publication remains available for
advanced historical assets. Signed immutable runtime reuse preserves original archive
bytes and reference/build identities. See [the contract](macos-manager-distribution.md)
and [scoped evidence](../history/reports/macos-installer-2026-10-08.md). No protected
environments or signing secrets had been configured at that checkpoint. As of
2026-10-09, both environments restrict deployment to `main` with P1oN review, and the
required secret names/variables are present. The first protected run
`37973923331` passed validation but stopped before import because the tooling build
did not select installed Rust 1.99.0. Preparation now explicitly selects the toolchain;
that failure was repaired. Protected run `38158685812` now passes all four stages and
publishes v0.1.6. Its exact source/build, notarization IDs, final hashes and outstanding
host qualification are recorded in the [v0.1.6 ledger](../history/reports/v0.1.6-signed-release.md).
Run `38173489174` passed all four stages and published v0.1.7. The
[historical v0.1.7 ledger](../history/reports/v0.1.7-signed-release.md)
records that build's identities, signed Claude discovery and remaining host checks.

Choose a candidate whose `.github/workflows/` matches current main, and defer workflow
changes until publication finishes. GitHub's release API requires workflow authorization
when the target commit's workflow files differ from the default branch;
[`GITHUB_TOKEN` cannot receive that authorization](https://docs.github.com/en/rest/releases/releases#create-a-release).
A workflow-only merge during signing can therefore leave valid signed assets unpublished
with HTTP 403. Inspect the tag/draft state before retrying. If neither exists, use a new
successful current-main candidate for the same unused tag; retain the earlier artifacts
and their distinct source/build evidence. Do not repoint an existing release tag or
change candidate provenance to make the retry pass.

The signed workflow compares candidate workflow trees with freshly fetched main before
signing and again before publication. A mismatch stops with a specific diagnostic.
These preflights do not freeze main: GitHub's API remains the final permission check if
another workflow change lands after the last fetch.
