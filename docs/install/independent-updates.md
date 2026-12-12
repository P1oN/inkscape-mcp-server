# Independent instructions and runtime updates

Current sources and the v0.1.7 signed prerelease include a permanent native launcher
and a macOS management application. These features are absent from historical v0.1.2
archives. Published distributions expose updates through `inkscape-mcp-update.json`. Historical
releases without that contract are skipped; an explicit request for one explains the
manual-installation requirement. Publishing a release does not migrate an existing
user installation automatically.

The [v0.1.7 signed prerelease](https://github.com/P1oN/inkscape-mcp-server/releases/tag/v0.1.7)
includes the native installation wizard, which prepares and verifies offline runtime/text,
client/skill changes and explicit bootstrap upgrades. The per-user app location is
`~/Applications/Inkscape MCP Manager.app`; existing legacy migration remains available.
See the [macOS distribution contract](macos-manager-distribution.md) for compatibility 2,
signed-bundle layout, recovery and qualification limits. Compatibility format remains 1;
text-only assets continue to support compatibility 1.

## One-time migration

On Apple Silicon macOS 15+, select/build a current complete package using the existing
setup flow, then opt into independent updates:

```sh
./setup.sh --rebuild --independent-updates
```

Existing settings and unrelated client preferences survive. Migration validates the
complete staged package with doctor and real STDIO/workspace checks before redirecting
recorded Codex/Claude bindings. It backs up the original settings and client configuration.
With this option, setup merges existing managed skills instead of replacing customizations.
An old ready package needs a current package first; updating just its server executable is
not sufficient. New clients still need `--connect-client codex` or `claude` during setup.

The default installation is `~/Library/Application Support/inkscape-mcp`. For an isolated
profile, pass `--install-dir /absolute/separate/directory`; the installation must not overlap
the source/ready package or drawing workspace. The source checkout and its local rebuild
flow remain available. Moving the old source/ready directory after migration does not
change the permanent client command.

For an already configured current package, the equivalent migration command is:

```sh
/absolute/package/bin/inkscape-mcp-launcher migrate --source /absolute/configured/directory
```

Retry that same command if a client binding change failed after staging. It checks the
existing installation before retrying; it does not replace the permanent launcher.

## CLI workflow

Make the native entry point available in the current shell:

```sh
export PATH="$HOME/Library/Application Support/inkscape-mcp/bin:$PATH"
inkscape-mcp --help
inkscape-mcp --version
inkscape-mcp update --check
inkscape-mcp update --instructions
inkscape-mcp update --runtime
inkscape-mcp update
inkscape-mcp rollback
```

To keep this PATH in future shells, add the export to your shell profile. The absolute-path
fallback is `"$HOME/Library/Application Support/inkscape-mcp/bin/inkscape-mcp"` followed by
these same arguments; commands work from any directory. Client registration always uses
the permanent `bin/inkscape-mcp-launcher` path and does not depend on PATH.

The default update channel is stable. Explicitly opt into prereleases with
`inkscape-mcp update --channel prerelease`; pass `--release vX.Y.Z` to select an immutable
version. A successful explicit update saves the channel, including a component no-op.
`--check` is read-only and does not save a channel or recover interrupted transactions.

A differing component installed from a private `local-candidate` build cannot
be ordered against a release by its build ID. An automatic check keeps it and
marks its plan row with `manual_update: true` and `changes: false`. Other
components with comparable versions remain eligible. To deliberately replace
the local component, review the desired release with `--check --release vX.Y.Z`
before explicitly selecting that release. Confirming a different component's
review does not authorize replacement of the local build.

Instruction updates contain server initialization, shared authoring guidance, prompt text
and the managed skill. Prompt names/arguments, schemas, typed tool implementations,
workspace guards and approval enforcement remain compiled. Runtime-only updates preserve
the currently selected text when compatible; incompatible pairs refuse and explain how to
request a combined update. Startup loads a single validated bundle once; running servers
retain their original text. An explicitly selected corrupt bundle fails clearly.

Progress goes to stderr; management results go to stdout. `--json` returns structured
results for version/check/update/rollback and structured operation/argument errors.
Exit codes are 0 for success or no update, 1 for failed operations and 2 for invalid
arguments. Commands never wait for input. With no arguments, the launcher starts MCP
offline and only JSON-RPC reaches stdout; startup never checks GitHub, launches Inkscape,
or restarts a client.

After activation, reconnect MCP and reload its skill when the result requests it. Existing
Inkscape sessions retain their original native helpers. Protocol compatibility is checked
before activation and the existing live wire checks reject incompatible helpers. No version
is garbage-collected in this iteration, so retained servers/supervisors/helpers keep their
paths. The launcher has a separate version; unsupported formats/minimum launcher versions
require an explicit Manager/launcher upgrade. The new wizard stages that upgrade after
exit; automatic background replacement remains out of scope.

## Graphical management

Manager itself now has a separate **Review Manager update…** action followed by explicit
**Update Manager and restart**. Its asynchronous check works even when runtime discovery
requires a newer launcher or settings.json does not exist. The signed app/bootstrap plan,
profile-preserving restart and interruption recovery are described in
[reviewed Manager updates](manager-self-update.md). Historical manifests remain unchanged.


Open `Inkscape MCP Manager.app` inside the permanent installation from Finder. It shows
installed runtime/revision, instruction and launcher versions; choose an update channel and
check available versions, update instructions/runtime/both, or roll back. Use **Choose
installation** for an isolated/custom directory. Current-source Manager also checks
GitHub asynchronously on each launch, with a 20-second overall deadline. Local setup
stays available offline. This check reads release metadata only; it never installs,
activates or recovers anything. MCP startup/reconnect remains offline.
The app calls fixed CLI commands with JSON results; all download, merge, compatibility,
transaction and recovery logic stays in Rust. Update failures and reconnect/reload requests
are displayed in the window. It does not launch Inkscape or restart clients.

### Edit an existing connection

On a verified installation, choose the folder, Inkscape app or clients, then use
**Review changes** and **Save settings**. Manager checks the connection with the selected
runtime and instructions. The folder picker changes the first workspace root. Additional
roots retain their order. Already connected clients keep their registrations. Select
**Add missing agent skill** to add a skill. Unchecking a client leaves it connected.
Reconnect your MCP client after saving to load the new workspace.

Settings changes preserve the active pair, permanent launcher and component rollback
history. A changed profile invalidates the reviewed settings. Check the installation and
review again. Use **Check connection…** and **Repair connection…** to inspect a
problem. If Inkscape moved, select its new location. For a damaged launcher, use
**Review repair** and check the files before **Repair now**. If the permanent
launcher lost its Runtime verification receipt, repair rechecks the signed files
before recording that verification. The current wizard keeps
the verified Runtime, instructions, workspace, client registrations, skills and rollback
record. Reconnect missing workspace volumes first. If Manager cannot verify the installed
pair, it stops. Older installers can still submit an explicit folder change together
with launcher repair. Rollback stops if restoring a
previous installation would remove the launcher or undo its executable permissions.

### Recent saved versions

`install-inspect` includes `update_history` for the selected installation. Each row
names the `component` (Runtime, Instructions or Manager), its `from` and `to` labels
and a `when` value in Unix seconds. The `time_source` is `record_modified`. This is
the saved file's modification time. The records do not store exact activation
times, and restoring a backup can change the displayed date.

Inspection follows up to four saved selections from the current pair, including
a matching wizard installation, and checks the last committed online Manager
update. Unchanged components are omitted. A short identifier can stand in for an
unknown release. The earlier Manager is identified by the first eight hexadecimal
digits of its executable's SHA-256 digest.

These records can be overwritten when a pair is selected again. Rollbacks can
therefore shorten the list. The reader stops at a repeated or unverifiable link
and reads less than 2 MiB of additional local data. Missing or unsafe records
can leave gaps. Pending recovery returns an empty list. Inspection never repairs
records or runs an earlier version.

### Choose versions

Discovery considers up to ten pages of 100 releases on the selected channel. Manager
tries the highest semantic version first, skips incompatible releases and stops on
invalid update metadata. It compares the runtime's distribution and instruction source
separately, including when a new distribution reuses an earlier runtime. For example,
after an instructions-only update to v1.2.0-beta.1 with runtime v1.0.0, a Stable check
can offer runtime v1.1.0 and keep the newer instructions. The reviewed plan explains
each component choice. The release pinned by the review cannot authorize a different
plan. An explicit CLI `--release` can select an older version.

New component transactions record the instruction source alongside their rollback
backup. For old installations with commit hashes as instruction labels, discovery
examines up to 16 earlier selections. For ambiguous history or a legacy `bundled`
label of unknown age, automatic updates keep that component. Select a known version
with `--release` to replace it. A missing or unreadable source record cannot establish
the installed instruction version. Runtime-only updates and rollback can proceed
when this optional history is missing and the transaction itself is intact.
Discovery and downloads release the installation lock. Activation acquires it
again and verifies the selection, both launcher files, settings and review
before writing. Before first installation, checks use bundled metadata.

Manual **Check updates** remains available before installation. A first-launch offer
explains that the offline installation must be completed before applying an online update.
**Review update**, **Instructions only** and **Runtime only** show the verified component
plan before **Update now**. Activation pins the release and rejects a changed review
identity. Checks coalesce; changing choices/root/channel or starting review/activation
invalidates an outstanding reply.

Published v0.1.7 is Developer ID signed/notarized; local development apps use ad-hoc
signatures. Native management-window acceptance is separate from automated AppKit checks,
Inkscape drawing/Undo acceptance and clean-machine use.

The client card displays the effective Codex profile and config.toml, honoring CODEX_HOME.
An existing other installation is offered as an explicit source selection. A removed legacy
source is eligible for recovery only when its exact registration, matching skill owner and
known upstream baseline agree. Known baselines are compiled project skill bytes or a fully
validated staged instruction bundle. A similar path name alone, an unknown baseline or an
unverified skill is preserved; deselect that client or reconcile its configuration manually.
Discovered launchers are never executed to establish ownership.

Review lists a confirmed stale-registration repair and managed-skill transfer with its
private backup directory. Confirm the reviewed installation, repair or settings change
to publish it. The transaction retains the full original config and skill (including baseline/additions), uses
the existing three-way merge/conflict refusal, and rechecks config/whole-skill identities
and source absence before activation. Later edits or a reappearing source require a new
review. Interrupted publication restores the old config and skill owner together; unrelated
settings, environment values, registrations and artwork stay preserved.

## Recovery and preservation

MCP startup waits up to two seconds for a brief installation-lock conflict, then reports
a retryable error if it is still busy; update commands retain immediate lock refusal.
Updates serialize local publication under an installation lock. Downloads use the
fixed GitHub repository through bounded HTTPS and approved redirect hosts. Lengths/SHA-256, archive
paths/links/entry/decompression limits, identities, target and interface compatibility are
checked before selection. Checksums from the same release detect corruption; they are not
independent publisher authentication. Downloaded setup scripts are never executed.

`runtime/<build-id>` and `instructions/<content-id>` are retained immutable selections.
`active.json` binds one pair; settings live in private `settings.json`. Managed paths refuse
symlinks, foreign ownership and writable-by-others paths. Skill merges use the existing
three-way baseline semantics and preserve extra user files. Conflicts retain proposals
outside skill discovery and leave the selected pair and installed skills unchanged.
A removed skill destination is skipped and reported in CLI/GUI results; updates and rollback
do not recreate it. Rollback also preserves destinations that were not changed by the
selected update, including a skill recreated by the user after a skipped update.

A durable journal covers skill-directory moves and the atomic selector change. Launch or
update recovers an interrupted transaction to the preceding pair before continuing. If
someone edited a skill after interruption, recovery preserves it and reports its backup
path. Rollback also refuses to overwrite later skill edits. Versions and transaction
backups are retained; automatic cleanup is deferred. Source/configuration/drawings and
Inkscape processes are preserved.

`inkscape-mcp disconnect --client codex` (or `claude`) removes an owned binding without
requiring runtime helpers.

### Remove a connection

Close MCP connections in your AI clients. You can leave Inkscape open. Choose
**Versions and history** → **Uninstall…**. Review the affected client settings,
skills and private backup location. You can also move the running Manager in
`~/Applications` to the Trash. Cancelling the review leaves the installation alone.

With the v0.1.13 launcher, `inkscape-mcp uninstall --json` only previews removal.
Check `installation`, `clients`, `client_paths`, `skills`, `archive` and the preserved
items. When `can_apply` is true, `inkscape-mcp uninstall --preparation ID` accepts
the exact `review_id`. Use the same installation directory and client profile for
both calls. Earlier launchers can act on the first call. Check the launcher version first.

Manager records connected client configuration paths independently of the last settings
save. If you connected another Codex profile, select that same `CODEX_HOME` and use
`inkscape-mcp disconnect --client codex` there before removing the installation
from the remaining profile. A recorded path outside the active profile can stop
removal. Manager never uses it to edit another profile. Skills in previously
disconnected profiles remain in place.

Removal moves the installation and unchanged managed skills to a private sibling
directory and saves the previous client configurations there. Keep this backup private.
Drawings, unrelated bindings, customized skills and source checkouts stay in place.
A fresh install leaves a preserved skill alone even at the same installation path.
Unrecognized files in the installation block removal. A migrated Manager must match
the verified copy in a retained Runtime. A damaged launcher must be repaired first.
If removal was interrupted, reopen the installed Manager and choose
**Restore connection…**. A review with `recovery_required` offers only to restore
the interrupted connection. A subsequent removal needs a new review.

## Asset production and publication

Native CI produces instruction and launcher archives/checksums plus an update-manifest
template alongside the complete runtime/source assets. The launcher archive includes the
management app. `build-instructions` derives shared guidance from
`migration/contracts/authoring-guidance.txt`; there is no second editable policy source.
`build-update-manifest` validates instruction and complete runtime identities without
executing archive contents. Publication binds the verified template to the new distribution
tag and refuses existing tags/releases.

The release workflow's optional `runtime_tag` references a previously published immutable
compatible runtime. Publication verifies its archive identity and retained publication
evidence, then references the original distribution rather than uploading/replacing it.
Publication itself builds nothing and executes no archive content. Instruction evidence
still comes from the selected successful main CI run. Real Claude CLI discovery passes
on v0.1.7 signed bytes; authenticated workspace interaction, clean-machine and broader
native drawing acceptance remain separate gates.

See [CONTRIBUTING](../../CONTRIBUTING.md) and the
[acceptance ledger](../history/reports/independent-updates.md) for the automated and native
checks performed for this implementation.
