# Contributing to the Rust Inkscape MCP server

Read AGENTS.md, docs/AGENT_HANDOFF.md, README.md and docs/agent-usage-guide.md first.
Preserve uncommitted work. The Python MCP implementation and paired comparison workflow
are retired; improve Rust against explicit contracts, invariants and regression scenarios.

## Development and checks

Use Rust 1.99.0 and the two locked Cargo graphs. Development, release guards and
signed-distribution checks use Rust and Bash; no Python or Lua is required.
`scripts/release-guard.sh` builds the portable release validator from the tooling graph
without its native SDK/application dependencies (`--no-default-features`).
Native libxml/clang development dependencies are required; on macOS set
`LIBXML2="$(xcrun --show-sdk-path)/usr/lib/libxml2.tbd"`. Inkscape 1.4+ is required
for CLI/native acceptance. `scripts/dev-tools.sh` locates pinned Cargo and the macOS
SDK, builds the development-only CLI in `rust/tooling`, and invokes a fixed command.
The development executable and its dependencies are never copied into ready packages.
Keep Tokio at the pinned 1.53.2 version or a verified newer version: 1.52.0 has a
[blocking-pool hang regression](https://github.com/tokio-rs/tokio/issues/8056).

Development/test profiles omit debug symbols and incremental caches in both Cargo graphs.
Release builds retain debug symbols for Sentry. For source-level debugging, opt in with
`CARGO_PROFILE_DEV_DEBUG=2 CARGO_PROFILE_DEV_INCREMENTAL=true`; those builds consume more disk.
See [development disk retention](docs/install/development-storage.md) for automatic package
retention, disposable acceptance output and explicit cache cleanup.

```sh
cargo fmt --check --manifest-path rust/Cargo.toml
cargo clippy --locked --all-targets --manifest-path rust/Cargo.toml -- -D warnings
cargo test --locked --manifest-path rust/Cargo.toml
cargo fmt --check --manifest-path rust/tooling/Cargo.toml
cargo clippy --locked --all-targets --manifest-path rust/tooling/Cargo.toml -- -D warnings
cargo test --locked --manifest-path rust/tooling/Cargo.toml
cargo build --locked --release --manifest-path rust/Cargo.toml
scripts/dev-tools.sh discovery --binary rust/target/release/inkscape-mcp-rust --matrix --output migration/results/discovery
scripts/dev-tools.sh manifests --binary rust/target/release/inkscape-mcp-rust --output .
```

After editing `migration/contracts/authoring-guidance.txt`, run
`scripts/dev-tools.sh sync-authoring-guidance` to refresh the generated initialization and
compose snapshots. The policy has one source; regression checks enforce snapshot consistency.

Regenerate llms.txt and llms-full.txt whenever the exposed surface or instructions change.
The generator queries the actual Rust STDIO server without launching a GUI. Frozen
migration/contracts remain the schema/instruction source. Failed discovery retains
completed requests, the pending request and stderr. Never conceal timeouts with retries.
Cargo tests compile native synthetic process/bus/engine fixtures with the same Rust toolchain.
The development crate covers archive traversal/links/checksums, owned ELF relocation,
bootstrap cleanup, Git-free source identity and Git worktree build watches. Historical
Python sources/tests, obsolete eval runners and their dependency files have been removed
at the user's request; original files remain available in Git history. Recorded historical
commands and provenance describe their original revisions, not current prerequisites.

For workflow or publication changes, run `scripts/test-publish-verified-release.sh`, Bash syntax
checks, `scripts/test-signed-distribution.sh` and actionlint. Release guard fixtures simulate GitHub and never publish a distribution.
For retained notarization recovery, use the fixed `resume-notarization` development command
described in `docs/install/macos-manager-distribution.md`. It reuses a saved submission;
it never signs/submits code or replaces final acceptance and publication gates.
Main changes go through PRs with both quick and native checks; see
[release operations](docs/install/github-builds.md#publishing-a-new-distribution).

## Required invariants

Keep tools typed and bounded. Reuse the edit pipeline, snapshots, Operation Records,
no-op handling and approval gates. Preserve originals, workspace/symlink protections,
SVG IDs/references and appearance; reject unsafe structural edits before mutation.
For each new typed geometry operation, document the allowed geometry, ID and operand
changes. Extend `engine-routes-acceptance` with an editable fixture containing painted
neighbors and local references. Check the rendered result against an independent
reference and verify the saved SVG's editability, fill and fill rule, surviving references,
paint order and unrelated nodes and attributes. Exercise unsafe and referenced-operand
refusals, then verify snapshot rollback and unchanged source bytes through STDIO in both
engine modes.
Use argument-list subprocesses, safe XML parsing and no arbitrary shell/code/extensions.
Do not add bitmap tracing. Do not commit, publish or send messages without authorization.
Windows is backlog. Prepared CI jobs are not evidence of real target validation.
Startup/reconnect/doctor/client checks must never launch Inkscape. Native acceptance is
separate from automated tests and requires authorization to launch a synthetic GUI.

## Package and regression acceptance

The builder requires all six native executables in one Cargo target directory:
server, permanent launcher, client manager, supervisor, INX helper and socket helper. Ready packages retain
fixed Bash interfaces, native context bridge and private D-Bus/GLib dependencies.

```sh
scripts/dev-tools.sh build-package --output dist/candidate --archive dist/candidate.tar.gz
scripts/dev-tools.sh package-acceptance --archive dist/candidate.tar.gz --output migration/results/package-cold
scripts/dev-tools.sh package-acceptance --archive dist/candidate.tar.gz --engine-mode shell --output migration/results/package-shell
scripts/dev-tools.sh socket-acceptance --binary dist/candidate/bin/inkscape-mcp-live --output migration/results/socket
scripts/dev-tools.sh doctor-acceptance --package dist/candidate --output migration/results/doctor
scripts/dev-tools.sh notices-acceptance --package dist/candidate --output migration/results/notices
scripts/dev-tools.sh launcher-acceptance --package dist/candidate --output migration/results/launcher
scripts/dev-tools.sh sentry-setup-acceptance --output migration/results/sentry
scripts/dev-tools.sh client-acceptance --package dist/candidate --output migration/results/clients
```

Package acceptance verifies FILES, relocates a real archive, uses empty PATH, executes
actual native INX/private-bus exchanges and checks headless edits, approvals, rollback,
records, no-ops, snapshots, resources and real CLI pixels. Socket acceptance separately
checks authentication, framing, geometry, render/export, tokens, input preservation and
rendezvous cleanup. Notices acceptance binds crate/native/Rust provenance to package
hashes and rejects damaged provenance. Legal audit gaps remain explicit.
Client acceptance uses real Codex in an isolated home and synthetic Claude; it checks
ownership, failed handshakes, symlinks, uninstall/skill archival and preserved drawings.
No installed user runtime or configuration is changed.

For server changes run the following bounded real-STDIO suites with
`--binary dist/candidate/bin/inkscape-mcp --output migration/results/NAME`:
`security-acceptance`, `frame-acceptance`, `startup-acceptance`,
`responsiveness-acceptance`, `defects-acceptance`, `diagnostic-acceptance`,
`compare-acceptance`, `special-file-acceptance`, `renderer-acceptance` and
`engine-routes-acceptance`. For authoring changes also run:

```sh
scripts/dev-tools.sh authoring-acceptance --binary rust/target/release/inkscape-mcp-rust --output migration/results/authoring
scripts/dev-tools.sh authoring-acceptance --binary rust/target/release/inkscape-mcp-rust --engine-mode shell --output migration/results/authoring-shell
```

These probes use deliberate editable flower/fold/snowball and overlapping-shape fixtures,
real CLI pixels, read-only report checks, approved deletion/no-op/restore and reference
refusal. Inspect the retained SVG and PNGs separately for silhouette quality.

`engine-routes-acceptance` checks a typed Boolean Union of three shapes, including a
hole, an overlapping painted neighbor, a clone of the survivor and a referenced-operand
refusal. The Difference fixture passes the returned region directly to
`compare_region` and checks bounds that include the consumed cutter and omission
when a surviving clone can repaint elsewhere. CI runs both Boolean operations
in `per_call` and `shell` modes. Separate STDIO sessions exercise Difference in
full discovery with raw Actions off and in the compact profile with live and
raw enabled in the environment. They verify the compact allowlist, refusal of
unadvertised tools and byte-identical saved SVGs across profiles.

Startup defaults to 128 fresh sessions/four concurrent
servers with immediate mutation/discovery and no retries. Responsiveness checks both
engine modes and owned process cancellation. Renderer checks require isolation.

```sh
scripts/dev-tools.sh source-archive --working-tree --output migration/results/source.tar.gz
scripts/dev-tools.sh install-acceptance --archive migration/results/source.tar.gz --output migration/results/source-install
```

Source archive export defaults to committed files and SOURCE_REVISION. Explicit
`--working-tree` snapshots omit that marker and report unknown revision. Source install
acceptance requires real Codex and existing pinned native tools/caches. It builds from
Git-free committed or unpublished sources, verifies the corresponding build identity,
registers an isolated client, merges/conflicts a customized
skill, renders through real CLI, uninstalls and reinstalls while preserving drawings.
It does not establish clean-machine installation or native GUI acceptance.

## Native helpers and explicitly authorized GUI acceptance

`rust/tests/helper_svg.rs`, `inx.rs` and `socket_helper.rs` cover frozen fingerprints,
reference remapping, local affine compensation, all ten INX operations, parser bounds,
input preservation and planned no-ops. The explicit native CLI gate is:

```sh
INKSCAPE_MCP_ACCEPTANCE_INKSCAPE=/absolute/path/to/inkscape \
  cargo test --locked --manifest-path rust/Cargo.toml --test inx real_inkscape_render -- --ignored
```

The Rust development CLI provides these opt-in native phases:

```sh
scripts/dev-tools.sh native-gui --package dist/candidate --output migration/results/native --phase setup
scripts/dev-tools.sh native-inx --output migration/results/native --phase capture --label before
scripts/dev-tools.sh native-socket --package dist/candidate --output migration/results/native-socket --phase setup
```

`native-gui setup` launches one isolated blank GUI, records its manifest, private bus,
context UUIDs and vendor hash, then verifies reconnect without another launch. Failures
retain the synthetic session. Every subsequent phase checks that exact manifest and
single window/document context. Evidence labels must be fresh ASCII alphanumeric/hyphen
names. No phase guesses a selection or operates on a pre-existing user window.

`native-inx` also supports `package` and `package-noop` for an owned synthetic single-run
text selection; these plan/review/apply style plus text through the public package tool.
Capture independent native Undo/Redo and compare the package before/after captures before
claiming one Undo transaction.

`native-inx` supports `insert`, `insert-text`, `style`, `noop`, `text`, `duplicate`,
`delete`, `group`, `ungroup`, `raise`, `lower`, `front`, `back`, `capture`, `stale-content`,
`stale-ids` and `stale-selection`. Perform selection and native menu Undo/Redo in the
recorded private app. Capture independent before/after/Undo/Redo SVGs with fresh labels;
operation phases require applied audit records and refusals/no-ops preserve artwork.
Restore the blank original, then run `native-gui --output DIRECTORY --phase close-owned`.
Graceful close requires the unchanged blank capture, unique bus owner, peer PID (or
Darwin context fallback), exact supervisor ancestry/private executable path, manifest
removal, bus shutdown and owned process exit. It never kills Inkscape by name.

`native-socket setup` creates a baseline rectangle/text. Select its rectangle and run
`--phase style`; select its text and run `text`. Both check changed output and repeated
no-op. Use the exact owned app's native Undo, then `verify-text-undo`, another Undo,
`verify-style-undo`, Undo baseline insertion and `finish`. `package-style` checks the
selected baseline root group without another selection; after native Undo run
`verify-style-undo`, Undo baseline and `close-owned`. Finish requires the blank original
and independent Undo/change/no-op evidence before graceful close. Full text/Redo remains
separate; CLI success or session cleanup never proves native Undo/Redo. See
[helper semantics](docs/live/live-helper-kernels.md) for timing and supported limits.

Documentation-only changes need command/link consistency and `git diff --check`;
rerun native GUI acceptance only when live behavior changes. Record fresh evidence and
limitations in the handoff. Never transfer historical GUI results to a new build.

For computed live styles and reviewed packages, run the owned snapshot/real-STDIO/CLI probe
(no GUI launch), with Inkscape CLI on PATH:

```sh
scripts/dev-tools.sh live-workflow-acceptance --binary rust/target/release/inkscape-mcp-rust --helper rust/target/release/inkscape-mcp-live --output migration/results/live-workflow
```

It retains SVG, resource/bounds reports, object/package PNGs and wire traces, checks original
preservation and stale/digest/approval/unsupported-backend refusals. This does not establish
native GUI package publication, Undo/Redo or artist pilot acceptance; follow the
[reviewed workflow](docs/live/reviewed-workflow.md) for those separate checks.

The authoring acceptance probe also checks explicit path closure/zero-length guards,
read-only fragment dry-run candidates, closed-shape advice and vector-only save refusal
(including hidden resource images) through real STDIO. Keep default-value fixtures and
all discovery profiles in sync when adding optional authoring parameters.

Independent update checks use the runtime manifest:

```sh
cargo test --locked --manifest-path rust/Cargo.toml --test update_instructions --test update_manager
scripts/dev-tools.sh build-instructions --output DIRECTORY --version VERSION --archive FILE
scripts/dev-tools.sh build-update-manifest --output FILE --tag TAG --runtime FILE --instructions FILE --launcher FILE
scripts/dev-tools.sh update-acceptance --package DIRECTORY --previous-package DIRECTORY --runtime-archive FILE --output DIRECTORY
```

The last command checks isolated package migration and all component download/rollback modes
with deterministic API fixtures. Explicit `--previous-package` must have a distinct compiled
build ID; per-component results and `report.json` state `runtime_exercised`, and same-build
acceptance records a runtime no-op rather than claiming download/staging coverage. The native
CI baseline is the same source with a fixture comment and a separately compiled identity;
it is never published. Optional `--profile DIRECTORY` retains an isolated profile
for explicitly authorized management-window acceptance. That probe does not claim real
Claude, clean-machine or native Inkscape acceptance.

### Native installer distribution checkpoint

For a private Developer ID update rehearsal on Apple Silicon macOS, use a verified
package and a new directory. Add `--keychain ABSOLUTE_PATH` to select a keychain.

```sh
scripts/dev-tools.sh build-local-candidate --package VERIFIED_PACKAGE --output NEW_DIRECTORY \
  --identity 'Developer ID Application: NAME (TEAM)' --team-id TEAM
```

This command signs and verifies the Runtime, Manager and DMG with secure timestamps.
It hardens native code, fixes the channel to `prerelease` and uses the tag
`local-candidate`. It skips notarization, Gatekeeper assessment and publication.
`local-candidate-evidence.json` records both `notarized` and `gatekeeper_verified` as false.

See [the distribution contract](docs/install/macos-manager-distribution.md) for the
new `build-distribution` and `installer-acceptance` development commands and scoped
limitations. Both require a verified package and a new output directory. These commands
do not publish or change the user's installation. Native Manager window acceptance
requires an explicitly authorized isolated profile. Ad-hoc checkpoints do not establish
Developer ID, notarization, Gatekeeper or clean-host acceptance.

For Manager self-update changes, run the ordinary Manager/release regressions and both Cargo
graphs above. The optional owned Developer ID replacement/restart fixture and its separate
interactive/final-package qualification limits are documented in
[Manager update validation](docs/install/manager-self-update.md#validation-scope).
