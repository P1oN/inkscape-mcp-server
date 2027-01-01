# Agent handoff — current status

## Single-document reports, saves and batch exports — 2027-01-01

The [delivery decision](adr/reports-and-delivery.md) describes a single parsed
SVG per report, locked saves and bounded staging for exports. On `82e077c`,
replacing the working file after parsing could mix two versions in one report.
An overflowing viewBox width caused a worker error. A failed save could remove
a replacement file. A batch with an eight-byte budget left one PNG after each
refusal. The regression tests exercise each case. A malformed viewBox now
produces a finding while the quality report still records its presence.

Local debug STDIO medians in milliseconds over seven requests after a warm-up,
using identical 100 × 100 SVGs with one group of rectangles, each with a distinct
fill and ID. The first number in each pair is `82e077c`. Normalized structured
reports and plans matched. Save used a fresh path each time, with both validation
reports compared and source and output bytes checked.

| Request | 100 rectangles | 3,000 rectangles |
| --- | ---: | ---: |
| Validate | 1.61 → 1.07 | 30.15 → 19.42 |
| Quality report | 7.63 → 6.31 | 180.86 → 159.91 |
| Inspect | 13.14 → 11.35 | 390.90 → 337.70 |
| Plan one 32 px PNG for the last ID | 3.81 → 0.49 | 99.99 → 5.44 |
| Save as | 23.02 → 26.99 | 85.84 → 44.83 |

Planning avoids building detailed object JSON for every element. Its timing
excludes Inkscape rendering. Extra filesystem checks have a visible cost for
small saves. Local Inkscape 1.4.3 CLI probes checked repeated refusal, successful
batch sizes and preservation of a relative SVG link across two exports with
both engine settings. These measurements do not establish native GUI behavior
or release qualification.

## Headless document integrity — 2027-01-01

The [headless edit decision](adr/headless-document-integrity.md) covers typed
document origins, staged object lookup, local SVG references and shared commit
logic. Reload now reads a real workspace `document.svg`, refuses lost sources
and verifies directory ownership before publishing or rolling back each file.
The [STDIO regression](../rust/tests/protocol_wire.rs) follows a reload through
an ordered batch, save, validation and byte-exact restore. Manager regression
coverage also checks rejection of a different component or channel after review.

The two-server startup and preview-retention cases already passed on `7a4a896`.
The same synthetic STDIO checks use a stub PNG exporter. They cover a second
process starting during the after-preview and pruning three pairs down to one.
These checks do not exercise Inkscape's native UI or a signed installation.

Local debug STDIO timings on 5,000 rectangles, median milliseconds over five
requests after one warm-up per case. Each row is one `apply_edits` call with
unchanged blue fills. All cases preserved working bytes and left history empty.

| Targets and edits | `7a4a896` | Indexed |
| --- | ---: | ---: |
| Last 64 IDs, 64 edits | 89.48 | 13.35 |
| Last 64 IDs, one edit | 36.07 | 10.43 |
| First 64 IDs, one edit | 7.72 | 10.21 |
| Last ID, one edit | 7.94 | 8.50 |

Duplicate detection visits the full tree even for IDs near the beginning.
The timing excludes rendering and publication and does not predict end-to-end
latency for edits that change the document.

## Working copies and Manager updates — 2026-12-12

Headless edits, restore and recovery share a per-document directory lock. Startup
maintenance skips busy documents. The writer checks the working SVG and journal
before reporting success. Reconnect all clients after upgrading. Older processes
do not honor the lock. See [troubleshooting](install/troubleshooting.md).

[Connection changes](install/independent-updates.md#edit-an-existing-connection) use
the installed pair and preserve component rollback. Repair verifies that pair before
fixing the launcher or Inkscape path. The [removal review](install/independent-updates.md#remove-a-connection)
binds the installation, client files and managed skills to a private backup.
Component updates compare the runtime and instruction origins separately,
release the installation lock during network access, and recheck the reviewed state
before publication. New transactions record instruction origins in their backup.
[Manager discovery](install/manager-self-update.md) checks candidate compatibility
with the selected and rollback pairs.

[Software updates](install/manager-self-update.md) follows Manager boards 45–46.
The opening window has 680 × 600 points of content. Private candidates report
connection updates separately from manual Manager replacement. Double-clicking
the single app in the [DMG](install/macos-manager-distribution.md) checks both
Applications folders before a per-user install. **Versions and history** (board 48)
starts with two versions and expands to component identities. The read-only connection
check uses an isolated verified Runtime copy. A local signed build is available
through the private candidate command in [CONTRIBUTING](../CONTRIBUTING.md).

The first integrated qualification on Apple Silicon macOS used build
`8a94195396280f9e` from `d88b24d`, before the new status view and retention
changes. It upgraded a private profile from the published v0.1.12 DMG, changed
workspace without reinstalling, rolled back and reconnected isolated Codex
app-server sessions. The package, installer, 19 interrupted publication
boundaries, signed Manager restart fixture, independent downloaded updates with
a deterministic transport, and 128 launcher sessions passed. This differs
from a second-Mac install or an interactive Inkscape GUI test.

Explicit maintenance preserves old previews without hashes. New operations
render the transaction bytes, validate complete bounded PNGs and bind their
before/after identities. Managed D-Bus edits recheck the selection after preview
and before dispatch. A bounded cleanup removes those files only
when their records expire, and skips busy documents. An interruption can leave
unreferenced files. Never infer ownership from a filename alone.

## MCP repository showcase — 2026-11-15

Five real authoring tasks now supply the README cover, workflow diagram, editable-output
illustration, quickstart and social-card candidate, plus a reusable bloom SVG. All were
authored through the configured MCP and visually reviewed; final SVG/PNG copies match
server digests. Newly created lines now explicitly use `fill:none`, including in batches,
so inherited paint does not violate the stroke-role contract. Cargo tests/Clippy/format,
ten server acceptance suites, both authoring engine modes and a two-mode STDIO line
regression pass. The installed runtime and native GUI were not changed or qualified.
See the [sprint report](history/reports/mcp-showcase-2026-11-15.md) for provenance,
client binary-transfer limitations and exact validation scope.

## Compact Manager settings — 2026-11-15

Approved Penpot boards 41–43 and the updated Settings states now have a native
implementation: version/source above short IDs, compact app location, and a
separate selectable full-value sheet with per-field Copy / Copy all, feedback,
scrolling and Escape dismissal. Existing update/recovery routing is preserved.
Strict native compilation, the extended AppKit regression in both appearances
and narrow widths, both `manager_task` wrapper tests and isolated interactive
frontend inspection pass. This is local source work on
`codex/manager-compact-identities`, not an installed/signed release. See the
[scoped report](history/reports/manager-compact-identities-2026-11-15.md).

## Manager update screens aligned with Penpot — 2026-11-14

The update flow now has separate Settings/identities, preparation, compact Review,
full exact changes, handoff, failure, recovery and completion views from Penpot
boards 33–40. Cancel immediately restores the offer while requiring a new verified
preparation; asynchronous results refresh the visible action. Manager startup errors
inspect recovery read-only. A separate plan-bound recovery receipt survives the
coordinator's failure report and prevents stale or premature restored banners.
See the [follow-up report](history/reports/manager-penpot-update-ui-2026-11-14.md) for
regression, interactive fixture, independent review and remaining package/host limits.
Real user installations/profiles/sessions and the original dirty checkout are preserved.

## Reviewed Manager self-update — 2026-11-14

Issue [#63](https://github.com/P1oN/inkscape-mcp-server/issues/63) is implemented in an isolated
worktree from `origin/main` (`1b1b8f3`). Manager discovery is separate from component checks,
uses its own backward-compatible immutable-release asset and does not need settings.json.
Verified staging, precise Review and an explicit **Update Manager and restart** confirmation
feed the existing Manager replacement/backup journal and installer file machinery.
Application and installation locks, a pre-exit readiness handshake and actual startup
acknowledgment with an atomic matching commit record protect coordinated app/bootstrap
replacement. Directory-inode locks coordinate the actual app destination; damaged baseline
installations can upgrade Manager with an explicit repair warning. Runtime/text, complete
profiles/skills and existing sessions remain selected and intact.

See the [update contract and recovery guide](install/manager-self-update.md) and
[validation report](history/reports/manager-self-update-2026-11-14.md). Automated/native
checks and independent final-diff review are recorded there with their actual scope.
Interactive product GUI, notarized final-byte/Gatekeeper and another-Mac qualification
remain separate; no release/tag or real user installation/profile/session is changed.

## Manager recovery and launch checks — 2026-11-13

Issue [#61](https://github.com/P1oN/inkscape-mcp-server/issues/61) adds evidence-based
stale legacy binding recovery and skill transfer to the existing prepared installer
transaction, with complete private backups, three-way merging and whole-skill/config
review guards. Unknown ownership is preserved. The UI displays the effective Codex
profile/configuration, including CODEX_HOME.

Manager launch now starts a bounded asynchronous read-only release check, including
before installation is complete. It compares installed/sealed offline component
identities, skips valid incompatible releases, preserves the chosen channel, and
invalidates stale replies. Online component actions review and pin the complete
release identity before activation. MCP startup/reconnect stays offline.

See the [scoped validation report](history/reports/manager-recovery-startup-2026-11-13.md)
for automated/native evidence, independent review and distribution limitations.
This source change is not a new signed release and does not modify any real user profile.

## Update recovery and live review guards

Interrupted component updates now check the selector backup, skill inventories
and recovery destinations before moving any skill. The regression tests kill a
lock-holding test process at seven staged publication and recovery boundaries,
verify idempotent recovery, and start the restored runtime through the permanent launcher.

Managed live packages require the task drawing to be selected again after
reconnect, including for approved no-ops. A synthetic D-Bus fixture changes the
drawing, selection and active window after review and verifies refusal without
dispatching an edit. Local acceptance also exercised a real ENOSPC during
post-switch history creation and an edit followed by a no-op after reconnecting
to the same native window with the previous helper.
See the [acceptance report](history/reports/update-resilience-2026-11-08.md).

## Manager installed in /Applications

Manager v0.1.8 can fail before Inkscape discovery when installed in
`/Applications`. The source fix confines the macOS system-directory exception
to read-only inputs of the running Manager. Installation uses a private copy of
the app after checking its signature and keeps the existing managed-write guards. The original
reproduction and ad-hoc development acceptance are recorded in the
[debugging report](history/reports/manager-applications-install-2026-10-13.md).
Signed-release acceptance is a separate step.

## Compact headless profile

`INKSCAPE_MCP_TOOL_PROFILE=compact` exposes ten tools for opening and locating
objects, approved Boolean Difference, verification, saving and restoring snapshots.
Full discovery also exposes typed Difference with raw Actions disabled. Both
profiles use the existing approval and working-copy transaction. See the
[workflow](agent-usage-guide.md#compact-headless-profile) and
[matched Codex CLI pilot](history/reports/compact-headless-profile-2026-11-07.md).

## Headless Boolean Difference verification

The #50 follow-up adds optional `changed_region` to an applied Boolean Difference
result. When present, the response supplies every required argument for
`compare_region`. Both pre-edit operand bounds and the saved survivor are covered
in SVG document units. Unreliable or indirect visual bounds are omitted.

The Difference import keeps the lower editable sibling's ID, paint and stacking
position, and refuses a referenced cutter. The real STDIO regression checks
structure, independent pixels, byte-exact rollback, focused comparison without
post-edit inspection, and bounds for a scaled, letterboxed canvas.

## Headless Boolean Union preservation

The #51 follow-up imports engine geometry into the original tree for `boolean_union`. The lowest
editable sibling keeps its ID, paint, fill rule and position. The other operands are
consumed only when surviving objects do not reference them. The import refuses an
unidentifiable or non-closed result or a changed coordinate frame or fill rule.

`engine-routes-acceptance` compares the saved SVG structure and rendered pixels
with an independent three-shape union, including a retained hole, a clone of the
survivor and an overlapping gradient-filled neighbor. It checks both unsafe operand
refusals and byte-exact snapshot rollback. The new regression caught unrelated SVG
attribute changes on the previous binary. Both engine modes passed locally with
Inkscape 1.4.3. See the [contributor checklist](../CONTRIBUTING.md#required-invariants).

The historical **2026-10-07** v0.1.2 prerelease surface includes installation/responsiveness
(PR #8), complete native Rust runtime and vector authoring (PR #9), computed live inspection
and reviewed packages (PR #10), and vector-quality guards/fragment dry-run (PR #11).
The [v0.1.2 tag](https://github.com/P1oN/inkscape-mcp-server/releases/tag/v0.1.2) identifies
the release source; each ready archive records its actual source revision/build ID and
has a separate SHA-256 checksum. Historical v0.1.0/v0.1.1 archives remain unchanged.

Read [README](../README.md), [CONTRIBUTING](../CONTRIBUTING.md) and
[agent usage](agent-usage-guide.md). The [backlog](RUST_NEXT_PLAN.md) contains unfinished
work, and [history](history/README.md) retains earlier checkpoint/acceptance evidence.
Check current code and Git status before relying on recorded results.

## Local Manager window refresh — 2026-10-12

The isolated `codex/manager-ui-refresh-v2` working tree groups client, workspace,
Inkscape and update choices into native cards, pins status and primary actions, and
collapses installation/version/component/recovery details under Advanced. Setup
uses Review installation → Install now; available updates use Update now. Missing
prerequisites and unavailable update/rollback actions are gated; operation errors
retain installed-version context. The Rust installer operations are unchanged.
Tooling tests, Clippy, formatting and strict native compilation pass. A hidden
AppKit fixture checks action routing, preparation invalidation, recovery and minimum
window layout in both appearances. The isolated real window opened correctly;
CUA timed out after folder selection, so native review/activation acceptance is
incomplete. No user runtime/client profile or Inkscape window was changed.
This UI is local and unpublished; see the
[scoped report](history/reports/manager-ui-refresh-2026-10-12.md).
MCP schemas/instructions are unchanged; no catalog regeneration or restart is needed.

## Local Manager DMG presentation — 2026-10-12

Isolated worktree branch `codex/manager-dmg-design` implements the approved
language-neutral DMG concept: editable SVG masters, native app icon, Retina background,
Applications shortcut and bounded native Finder metadata generation without Finder
automation. A verified Manager copied to `/Applications` stays there; the existing
per-user relocation/recovery path remains the default for launches elsewhere.
Both Cargo test/Clippy/format graphs, the explicit mount/convert/remount regression,
release fixtures, final-layout runtime package acceptance and the runtime-only
19-boundary installer matrix pass locally. The signed-Manager matrix correctly
refuses this ad-hoc helper/tooling at its Developer ID preflight.
The local ad-hoc preview is unnotarized, not a release. Finder showed the earlier
layout's artwork/icons; metadata adds a titlebar allowance. The resize follow-up
fades the artwork to white at its right/bottom edges and seals the background inside
the app before signing, removing the separate root background directory.
A CUA window-binding failure prevented a final visual capture;
final readonly mount, signature/icon and background-alias checks passed.
See the [scoped evidence](history/reports/manager-dmg-design-2026-10-12.md).
No installed runtime/client settings, Inkscape GUI or original checkout was changed.
The user authorized committing this work and opening a PR; no release is published.
MCP schemas/instructions are unchanged, so
no catalog regeneration or server restart is required.

## Published signed prerelease — 2026-10-12

[v0.1.7](https://github.com/P1oN/inkscape-mcp-server/releases/tag/v0.1.7) is published
from `684ce4c9f4721243fde45ab6a3727332b2b07e50`. Main CI `38171170748` and protected
release run `38173489174` passed. Build `65afcd383ad71d71`, Team `DN263AX69U`, has
Accepted Runtime/Manager/DMG notarizations, final signed package/installer/distinct-update
checks and 128/128 launcher sessions with four workers. All 15 remote asset digests/sizes
match the verified inventory; the tag points to the exact source and the release is immutable.
The published runtime repairs modern Claude discovery; Manager helper I/O has bounded
operation/read/write deadlines and termination escalation. Actual Claude Code 2.1.296
fresh isolated installation, two healthy discovery connections and owned disconnect pass
on these signed bytes, preserving unrelated settings/artwork. No authenticated model or
workspace-tool session is claimed. See the [release ledger](history/reports/v0.1.7-signed-release.md).

The initial signed candidate passed final acceptance but publication failed when PR #38
changed main workflows during signing. The current-main retry succeeded with workflow
merges deferred. The follow-up adds workflow-tree preflights and release-window guidance.
PR #38 retains failure/cancellation containers with executable permissions; actual protected
cancellation upload and whole-job recovery still need qualification.

Priority 1 remains open for the full [another-Mac matrix](install/another-mac-acceptance.md),
clean-host source bootstrap, authenticated real-client workspace interaction, separately
authorized live reconnect and remaining storage/media failures. Same-host v0.1.6 Chrome
quarantine/Finder mount and retained headless-session tests have separate scoped evidence.
The Documents-profile lock-file open stall has a retained native sample; bounded Manager
recovery passed, but its filesystem cause remains unproven. No user installation, client
settings or Inkscape windows were changed by these isolated checks.

The other-Mac user reports that v0.1.7 Manager installation completes smoothly,
but checking updates before runtime installation produces a missing
`~/.codex/settings.json` error, and connecting Codex reports the client missing
despite the desktop app being installed. The user confirms they did not select
`~/.codex` through the installation picker and reports the desktop app in
`/Applications`. The origin of the selected installation path remains unconfirmed;
runtime installation/reconnect acceptance remains open. The follow-up makes
update-before-install explain the required next action without creating files,
shows the selected installation path, and registers the default Codex selection
for both app and CLI through their shared profile without requiring executable
discovery. Local complete installer acceptance without a synthetic Codex CLI,
19 recovery boundaries and an isolated native window check pass; see the
[first-install report](history/reports/manager-first-install-2026-10-12.md).
This is not yet a published fix.

## Historical release follow-up — 2026-10-09–10

On 2026-10-10 the user requested removal of all Python, including historical sources.
The active signed-release guards now use `scripts/release-guard.sh`, a portable Rust
binary in the existing tooling Cargo graph (`--no-default-features` avoids native SDK
dependencies). Rust and Bash fixtures retain signature/receipt/reference/archive and
publication/recovery refusals. All 62 Python files, the retired source archive, obsolete
eval runners and version/dependency files were removed. Historical reports, JSON evidence
and license/provenance records retain their original scope; original sources remain in Git.
No MCP schema or runtime instruction changed in that removal. The signing-identity issue
was subsequently resolved and protected delivery passed in v0.1.6.

PR #30 is merged as `6499d29ea3a067963efa3ecb07134c2fb7b668d1`.
[Main native CI 37851864135](https://github.com/P1oN/inkscape-mcp-server/actions/runs/37851864135)
passes and supplies build `f80f0fd90eef4ad9`. Local signing/notarization of those
exact CI inputs succeeds, but final installer/update qualification exposed missing
per-actor runtime receipts; concurrent launcher startup also exposed lock starvation.
That candidate remains unqualified and unpublished.

The follow-up verifies and records the installed bootstrap's exact bytes and signer
when a management helper stages a runtime, and independently verifies probe callers.
Launch releases the recovery lock after reading the selector/settings snapshot, before
hashing immutable runtime/text trees. The signed release gate now requires 128 successful
sessions with four workers against the final installed launcher; installer success is
recorded only after its last independent probe.

Local validation includes 37 library tests, nine serial update-manager tests, tooling's
20 tests, Clippy/format and release guard fixtures. Modified signed tooling passes the
installer/update matrices against the original signed CI Runtime. A freshly compiled,
Developer ID signed helper passes isolated installation and 128/four-worker startup
(16.65 seconds); it is not a newly notarized Manager or fresh CI artifact.
PR #31 is now merged as `97707eac7f60723affd083dd72f5c407cd653a99`; its quick/native
CI and review status passed. Fresh main CI `37970554352` passed. GitHub now has
`release-signing` and `release-publication`, restricted to `main` with P1oN review.
Repository Team ID is `DN263AX69U`; all three signing secret names and required
notarization variables are present. Secret contents were not retrieved. First protected run `37973923331` passed
candidate validation but stopped before import because the installed Rust 1.99.0
toolchain was not selected. Preparation now pins its tooling-build environment;
the regression fixture starts with inherited `stable`. PR #32 merged as `09a626e`;
fresh main CI `37977730375` passed. Protected rerun `37981279488` passed candidate
validation and built tooling, then codesign reported that the requested Developer ID
identity was unavailable in the imported keychain. The configured name matches the
valid local identity; remote export/private-key and trust state remain unverified.
The user updated both certificate secrets on 2026-10-10; attempt 2 failed with the
same unavailable-identity error. A public certificate/identity preflight now checks
exact identity and reports trust errors before notarization; protected execution of
that diagnostic is pending. Investigation also found that the temporary keychain
was absent from the search list and the local certificate uses G1 while the runner
explicitly installs G2. The repair supplies pinned public G1/G2 intermediates and
preserves/restores the search list; native public G1 chain validation passes.
Protected execution and final signed qualification remain required. No release has been published. See the [scoped ledger](history/reports/signed-runtime-receipts-2026-10-09.md).

## Priority 1 development checkpoint — 2026-10-08

This branch implements typed first-install preparation/activation/recovery,
per-user Manager relocation, Runtime app layout, native installer UI and protected
signed-release preparation/publication jobs. The latest complete **local** signed candidate
is Runtime/helper build `1a52d477e623f8d5` (dirty source revision
`8762cfe238a0074a58c63c062b8f703c481a2ee7`) in
`.inkscape-mcp-local/priority1-signed3-complete2`. Developer ID Team `DN263AX69U`
is verified. Its Runtime, Manager and DMG are Apple Accepted and stapled; all tickets
validate. Final DMG SHA-256 is
`f84aed5a88c6decaa55209903554168845d393ca1c36d2358e52b6e258e58aa8`.

The local notarization profile is restored. Recovery reuses original Runtime submission
`1609561d-6737-44f7-9453-40098fd160da` and Manager submission
`39afddcd-d7a9-444b-911c-daea6e68004b`; no resigning or duplicate submission occurs.
The fixed local assembly creates one DMG submission,
`bd3fb7e8-fbd5-48b6-890f-4b1d5d64cc82`. Retained input/log/CodeDirectory identities
are verified before stapling. This is recorded local recovery, **not** a successful
main-CI candidate or protected whole-job interruption qualification.

`priority1-signed-final3/report.json` independently verifies 25 signed paths, Developer ID
Team/authority, secure timestamps and applicable hardening; all three tickets; current-host
app and DMG Gatekeeper; actual runtime/launcher extraction; and the Manager in a read-only
mounted DMG without launching it. The mount is detached. Runtime archive/offline payload,
code inventory and Runtime bundle remain unchanged through reuse. Final update manifests
and checksum sidecars bind actual assets. `LOCAL-PREPARATION.json` and the report remain
publication_eligible=false. No synthetic CI/publication receipt is created.

The finalized Runtime package passes relocation/rendering/approval/no-op/preservation
acceptance (453 files). The **stapled** Manager passes the 19-boundary installer matrix,
including custom-engine preservation, missing-engine picker recovery, foreign/ownership
refusals, legacy/custom-root migration, skill and component recovery. Signed-payload
failed-probe mutation is intentionally skipped; the separately scoped ad-hoc fixture
covers it. Distinct-runtime instructions/runtime/combined updates and rollback pass,
with real native doctor/STDIO/workspace probes and synthetic client profiles.
Reports: `priority1-signed-package3`, `priority1-signed-installer3-final`,
`priority1-signed-updates3` and `priority1-signed-final3` under `migration/results/`.

PR #30 review repairs isolate unsafe/invalid/oversized client configurations, report
client diagnostics in the Manager, and skip unmanaged/foreign-owned skills without
adoption. Staging retains signer verification bound to the runtime inventory and exact
helper bytes; normal launch checks that stored result without invoking `codesign`.
Signed-release preparation limits credential inheritance and supports empty optional
arguments on Bash 3.2. Publication verifies and publishes drafts by numeric release ID.
These source changes postdate the signed candidate above; its notarization/native
acceptance evidence does not qualify the repaired helper or Manager bytes.

Review-repair validation: Rust test targets pass, with the nine update-manager tests
run serially after a parallel run exceeded the startup initialization deadline.
Tooling's 20 tests, both Clippy/format checks, release publication/refusal/recovery
fixtures, Bash 3.2 empty/populated arguments and credential-inheritance fixtures,
actionlint and the Manager Objective-C syntax check pass. Native GUI and fresh
signed-artifact qualification were not repeated for these source changes.

Before these review repairs, Rust validation recorded 337 passing tests/two opt-in
ignored, tooling 20, both Clippy graphs and format checks. The engine repair preserves executable saved
paths and repairs only missing/non-executable saved paths without changing other
settings. The compiled adapter fixture exercises the actual approved headless engine;
copied-app first execution timed out with quarantine retained and remains unqualified.
No MCP surface/instruction changes require an installed-server restart in this iteration.

Earlier complete build `7ad414e1314fd62b` retains separately bound native Cocoa
relocation/workspace/first-install/no-op evidence and signed instructions-only reuse
with exact Runtime bytes/submission. Those GUI observations are not transferred to
new helper bytes. Fixed `resume-notarization` recovery of retained containers and
changed-ZIP/same-Team-changed-payload refusals remains separately recorded.

The four-job release flow now checks public repository `SIGNING_TEAM_ID` before
retrieving a candidate and passes that same value through preparation, verification
and publication. Six actual validation-shell cases, actionlint, signed-release guard
fixtures and existing publication fixtures pass. The setup guide distinguishes repository
Team configuration from protected signing secrets/variables. No GitHub configuration
or credentials were exported/written. Last read-only inspection finds no release
environments, signing secrets or variables; Claude Code is absent on this host.

Priority 1 remains open: protected CI setup/execution, a successful committed main-CI
candidate, complete signing-job interruption qualification, browser-quarantined
other-Mac online/offline/client acceptance, clean source bootstrap, real Claude and
broader release review are unqualified. The user has authorized committing/pushing this
candidate and opening a draft PR for CI/review. No release is published.
See the [distribution contract](install/macos-manager-distribution.md) and
[scoped ledger](history/reports/macos-installer-2026-10-08.md).
The user's installed runtime/client settings and Inkscape windows remain untouched.

## Implemented

Current unpublished sources implement independent text/runtime updates: a permanent native
launcher, typed verified assets, guarded skill merging, transaction recovery/rollback and a
macOS management app. Native packages now contain six Rust executables. Migration remains
opt-in; the user's installed runtime and clients were not changed. See the
[guide](install/independent-updates.md) and [acceptance ledger](history/reports/independent-updates.md).
Local CLI/package and explicitly authorized isolated management-window checks passed;
published GUI downloads, live Inkscape reconnect and full media-failure qualification remain
in the backlog. An earlier default-parallel run reproduced the native launch/lock regression. The
2026-10-08 checkpoint above repairs and verifies it; historical failures remain in the ledger.
PR #26 review repairs add bounded startup lock waiting, absent-client/skill preservation,
window-close protection and verified distinct-runtime CI acceptance. Final local checks:
326 runtime tests/two opt-in ignored, 17 tooling tests and both fmt/Clippy graphs passed;
see the ledger for build-bound package and automated Cocoa delegate evidence.

Current sources (PR #12): setup replaces existing MCP registrations and skill trees
while preserving configuration/preferences and supplementing missing optional settings.
Source edits/unknown revisions rebuild automatically. The published v0.1.2 archives retain
the previous preserve/refuse installation policy. See the [upgrade ledger](history/reports/setup-upgrade.md).

- Rust STDIO server, native client manager, separate GUI supervisor, one-shot INX helper
  and socket bridge. Active build/development/packaging use Rust/Bash. Ready runtime
  packages omit Python, wheels and inkex, retaining fixed Bash interfaces, the Objective-C
  context bridge and private D-Bus dependencies.
- Automatic source preparation/rebuild, offline local tooling, ready runtime packages,
  compiled source/build identity, bounded client registration, managed skill merging and
  uninstall archival. Existing settings/customizations/drawings are preserved.
- Bounded blocking workers and serialized edits/rendering, original-file preservation,
  workspace/symlink guards, snapshots, Operation Records, rollback and genuine no-ops.
  Owned process cancellation does not promise transaction undo.
- Workspace discovery/portable artifacts, named groups/layers, appearance-preserving
  reparenting within conservative limits, focused previews, stable-ID replacement and
  bounded declarative repetition. See [usage](agent-usage-guide.md).
- Shared editable-vector guidance, explicit stroke/closed-shape roles, bounded CSS/path
  and hidden-geometry advice. Creation can enforce explicit closure/zero-segment refusal;
  vector-only save refuses raster or unknown resource content before publication writes.
  Fragment dry-run returns a structural candidate without document/history writes.
  No automatic cleanup, general occlusion inference, bitmap tracing or raster substitution.
- Full profile: `live_inspect_objects` and `live_change_package` provide computed static
  paint/resource inspection and reviewed style/transform/text packages bound to document,
  selection, content and canonical edits. Apply uses the existing guarded native helper.
  No-op/refusal/recovery are explicit; runtime Undo verification remains conservative.
  See [reviewed workflow](live/reviewed-workflow.md).

The surface remains **112 tools, seven prompts and 18 resources**. Policy has one source:
`migration/contracts/authoring-guidance.txt`; schema/instruction snapshots and catalogs
are synchronized, not independent policy copies.

## Validation and limitations

| Evidence | Status and scope |
| --- | --- |
| PR #11 `a865fca` | [Native macOS arm64 CI passed](https://github.com/P1oN/inkscape-mcp-server/actions/runs/37372260969), including default-parallel native tests, both Cargo graphs, release/discovery, package/STDIO/setup/CLI checks |
| First CI attempt | No hosted macOS arm64 runner was acquired; no steps ran. A fresh attempt acquired a runner and passed; cancellation was not a source/test failure |
| Vector guards local acceptance | 308 sequential runtime tests passed/two opt-in ignored, tooling 15, both fmt/Clippy graphs, 16 discovery profiles, both CLI authoring modes and ten STDIO suites; [ledger](history/reports/vector-quality-guards.md) |
| Earlier local parallel failure | Managed launch/lock test failed before publication. It remains recorded; a later CI pass does not erase the failure or establish that a suspected race is fixed |
| Native GUI | Owned synthetic live style/text pair, no-op, one Undo/Redo with equal SVG/PNG pairs and stale-request guards passed for the build in the [live ledger](history/reports/live-drawing-workflow.md); not transferred to a later binary |
| Review | Older CodeRabbit reviews were skipped due to file count. A successful status is not by itself a completed human/code review |
| Release vs installed runtime | Distribution publication does not replace the user's configured runtime. Rebuild/select the new package and reconnect MCP to activate it, preserving Inkscape GUI |

Release/source archive checksums and actual package identity belong to their published
assets and release notes. The [release follow-up](history/reports/v0.1.2-release.md) records
documentation reconciliation and the committed-source PAX metadata repair. Historical local build hashes remain in their original ledgers.
Clean-machine Apple Silicon, real Claude, real artwork/artist and broader human-review
race acceptance remain pending or user-deferred; Intel/Linux execution and Windows port
remain separately scoped. Ad-hoc macOS signing is not Developer ID/notarization.

## Dependency review

Earlier coordinated patches from PR #15 are incorporated. A follow-up replacement for
Dependabot PRs #21–25 aligns base64 0.23.1, toml 1.1.6 and toml_edit 0.25.15 across both Cargo
graphs, refreshing both locks and explicitly parsing TOML documents in package-notice readers.
Local runtime/tooling tests, both fmt/Clippy graphs and release/package notice checks passed;
hosted required CI remains pending on the replacement PR. Historical Python and manifest-only
sha2 0.11 updates were declined; see the [review ledger](history/reports/dependency-pr-review.md).

## Repository maintenance

Local development storage now uses small development/test profiles (no debug symbols or
incremental caches; release symbols unchanged). Failed private builds clean their staging;
successful builds skip duplicate archives. Successful source setup sweeps marked old packages
while retaining recent/selected/running/workspace paths. Automated acceptance can use
`dev-tools.sh --temporary-output` to delete passing scratch output and retain failures.
See [policy and explicit cache cleanup](install/development-storage.md). Historical evidence,
unmarked builds and independent-update profiles are preserved; no MCP surface change.
Validation: isolated cleanup/build/output guard fixtures, 17 tooling tests, tooling Clippy,
both format checks, Cargo manifest parsing, Bash syntax, release guard fixtures and
actionlint v1.7.7 passed. Tooling target rebuilt to approximately 663 MiB locally (previously
5.2 GiB; this is a measured checkout, not a future size guarantee). The older installed
package doctor probe refused linked assets before publication and retained its scratch
output; no new native GUI acceptance or installed-runtime change is claimed.

The repository was detached from its fork network on 2026-10-06; GitHub reports `fork=false`.
Git history and exported PR/release metadata were backed up beforehand. Existing PRs and releases
remained available after detachment. Issues, Dependabot alerts/security updates and private
vulnerability reporting are enabled; Wiki is disabled. Main requires PRs, resolved threads and
quick/native CI with no force-push/deletion or bypass. Release tags are protected and new releases
are immutable. The maintenance workflow changes provide weekly dependency updates, issue forms,
separate early checks and publication from verified main CI artifacts; see
[release operations](install/github-builds.md#publishing-a-new-distribution).
Local release guard fixtures validate refusal and staged publication without publishing a release.

## Next work and rules

Use the [single backlog](RUST_NEXT_PLAN.md). The [archived handoff](history/agent-checkpoints-through-pr11.md)
retains previous checkpoint counts and detailed delivery history.

2026-10-08: another-Mac installation feedback identified missing first-install UX in
Manager, stale loading/error state and repeated macOS component approvals. The user
requested an implementation plan and has requested Apple Developer access; membership and local signing/notarization credentials are now verified; protected CI
credential setup and signed artifact qualification remain pending. The [active installation/signing/release plan](RUST_NEXT_PLAN.md#smooth-macos-installation-and-signed-releases--implementation-plan)
scopes the offline DMG/native wizard, preservation/recovery, explicit bootstrap upgrade,
Developer ID/notarization and evidence-bound release preparation/publication. v0.1.4
published independent updates and v0.1.5 retained them; earlier “unpublished” statements
above retain their original checkpoint context. Planning changes do not implement the
wizard/signing or authorize publication/installed-runtime changes. Validation for this
documentation update: link/path consistency and `git diff --check`; no native GUI or
signed-package acceptance was performed.

Follow [AGENTS.md](../AGENTS.md) and CONTRIBUTING: typed bounded tools, existing approval
gates, snapshots/records/no-op handling, original/reference/appearance preservation, no
arbitrary execution or tracing. Startup/reconnect must not launch Inkscape. Preserve user
windows; native acceptance uses explicitly authorized owned synthetic documents.
Approval tokens are client-supplied markers, not authenticated consent. Commit, push,
release or installation requires user authorization; the user authorized documentation,
PR #11 merge and release publication on 2026-10-06, then this independent-update
documentation/PR on 2026-10-07. The latter authorizes committing/pushing this branch and
opening a PR into `main`; it does not authorize merging, publishing a release or changing
the installed runtime. Restart/reconnect the selected MCP to load changed instructions while
preserving GUI; existing GUI sessions retain their existing native helpers.

Cleanup PR review follow-up: relative/bare MCP commands now refuse cleanup conservatively.
Temporary acceptance cancellation supervises only its owned child, bounds shutdown to five
seconds and retains output. Isolated relative-process and stalled-child fixtures pass.

## Installed launcher identity follow-up — 2026-10-12

Published v0.1.7 Manager relocation, v0.1.6-to-v0.1.7 runtime update, rollback,
retry and no-update checks passed in the existing isolated profile. Settings and
SVG bytes were preserved; identical instruction content was reused. Rollback
exposed an incorrect launcher build label when the bundled helper differs from
the permanent launcher. Operation/version responses now reuse byte-verified
bootstrap discovery; the executing helper has its separate installer identity.
See the [scoped evidence](history/reports/installed-launcher-identity-2026-10-12.md).
This source repair still needs fresh CI/signed qualification. Another-Mac and
live/client gates remain open; no user's installation or Inkscape windows changed.
