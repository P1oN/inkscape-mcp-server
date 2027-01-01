# Consistent reports and file delivery

## Context

An inspection used to read the working SVG separately for the summary and
each resource. Replacing the file between reads could put an old object
count next to a new tree. A save could validate different bytes from those
it delivered. A failed batch could leave unreported files because it
published each item before checking the total encoded size.

## Decision

- [ParsedSvg](../../rust/src/document.rs) owns a document and its ordered
  element handles for one request. [Inspection](../../rust/src/inspect.rs),
  [validation](../../rust/src/validate.rs) and [quality](../../rust/src/quality.rs)
  derive each single-document report from one parse. The handles expire with
  the report. The typed viewBox reader accepts four finite numbers. An
  invalid attribute remains available to the validator for a finding.
- [Save](../../rust/src/save.rs) takes the document lock and runs recovery
  before reading. It validates those bytes once, checks the working copy
  again and verifies the published bytes before recording success. Both
  validation fields describe that input, including the same font observations.
  A short advisory lock on the destination directory coordinates saves
  from different documents. Overwrites still require approval and recheck
  the previous file before replacement.
- [Workspace publication](../../rust/src/workspace.rs) keeps the staged file
  descriptor open. Exclusive creation and replacement share the write and
  sync path. Failure before publication needs no destination rollback.
  A directory sync failure can leave a published file. Recovery checks file
  identity and contents before undoing a write.
- [Batch exports](../../rust/src/export_batch.rs) and region comparisons
  share [staging and publication](../../rust/src/render.rs). A batch checks
  object IDs directly against the parsed elements, prepares the SVG and its
  dependencies once, then counts encoded bytes during staging. Small items
  stay in memory up to 256 KiB each. Larger ones spill to private temporary
  storage. Only after all members succeed does publication begin. The server
  opens each resource URI to verify file identity. A partial failure triggers
  cleanup of verified outputs. An uncertain outcome returns an inspection
  warning with artifact links.

## Consequences and verification

The report guarantee applies to one SVG. Collection consistency and individual
reports can observe changes between calls. Staging trades temporary disk space
for bounded memory. Files become visible individually. Process termination
during publication can leave partial output, and advisory locks cannot prevent
external writers from racing the final filesystem operation. Separate documents
in an export set still commit independently.

Unit tests replace files during inspection and publication. The
[package probe](../../rust/tooling/src/acceptance.rs) exercises invalid viewBox
input, save guards, an encoded PNG larger than its projection, repeated refusal
and successful artifact readback through real STDIO in both engine modes.
