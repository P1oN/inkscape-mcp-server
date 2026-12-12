# Rust server troubleshooting

Run `./setup.sh` again to review Inkscape/workspace paths, then start `./run-mcp.sh`.
Source builds require the pinned Rust toolchain and native libxml/clang/GLib dependencies;
a ready archive avoids user compilation and development-tool installation.
The launcher's errors go to stderr; MCP STDIO stdout is reserved for protocol messages.
Use the configured Rust executable's `--doctor` for read-only dependency diagnostics.
Doctor does not launch GUI or repair the user's system.

## Check an installed connection

From a build that includes `connection-check`, give the launcher the absolute
installation directory. For the default installation, run

```sh
root="$HOME/Library/Application Support/inkscape-mcp"
"$root/bin/inkscape-mcp-launcher" connection-check --install-dir "$root" --json
```

The command returns an overall `status` and a `checks` array. Each entry has a
`name`, a `status` of `ok`, `warning`, `error` or `skipped`, and a short `detail`.
Exit code 0 means a report was produced, even when it identifies an error.
Invalid arguments return exit code 2. The report omits paths, credentials and
client configuration values.

- If an update was interrupted, recover it in Manager before checking again.
  This command never performs recovery or changes the installation.
- The Inkscape check looks for an executable on the saved path without launching
  Inkscape. The workspace check tests read access to every saved folder.
- Codex and Claude checks inspect registrations in the current profiles,
  including `CODEX_HOME`. A match cannot confirm an active client session.
- Runtime and instruction files are verified separately from the MCP handshake.
  The probe requires a trusted Developer ID Runtime and launcher, and the
  existing verification receipt for that launcher. A legacy installation can
  report file integrity while skipping startup. The probe runs a verified
  private copy of the Runtime app with a copy of the selected instructions.
  Allow temporary disk space for both copies. A successful probe covers
  initialization, tool discovery and a workspace request in an empty temporary
  directory. No client is restarted and no user drawing is opened.

## Working copies and live sessions

For a headless working copy, `document is busy` means another operation holds its
directory lock. Allow that operation to finish and retry the refused request.
Startup cleanup skips busy documents. The filesystem must support advisory directory
locks. After upgrading, reconnect all MCP clients that share the workspace so every
server uses the lock. Keep the managed document directories in place while editing.

If live reconnect succeeds but editing is unavailable, explicitly select the intended
window/document. Reconnect clears edit readiness. An uncertain operation result requires
inspection before any retry. Preserve trace, Operation Records, document IDs and artwork
if a historical native incident recurs; see [the next plan](../RUST_NEXT_PLAN.md).
Do not use retired Python server entry points. Do not close user windows or kill Inkscape.
