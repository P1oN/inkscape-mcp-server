# Identity and publication in headless edits

## Context

The name `document.svg` can identify a user's file or the default name of a
new drawing. A batch can delete a node and create another with the same ID.
Several spellings of a CSS URL can name the same gradient. Each case requires
an explicit rule for identifying the object that an operation may change.

## Decision

- [DocumentSource](../../rust/src/document.rs) distinguishes opened files, saved
  live captures, generated drawings and entries discovered during maintenance.
  Only file-backed documents have a source path to protect and reopen. Reload
  keeps the original workspace root and walks the saved relative path again.
- [ObjectIndex](../../rust/src/object_index.rs) resolves unqualified IDs in the
  staged DOM and reports ambiguous targets. [Batch execution](../../rust/src/batch.rs)
  can reuse node handles across style and transform edits. It drops them before
  any other operation, including renames and subtree removal. A new mutation
  must preserve both IDs and node lifetimes to qualify for reuse.
- [Reference handling](../../rust/src/identity.rs) collects and rewrites local
  fragment references through the same traversal. The [CSS tokenizer](../../rust/src/css_assets.rs)
  identifies URLs, including quoted ones. [Inline edits](../../rust/src/style.rs)
  replace the winning declaration's value in the original text. This preserves
  unrelated declarations, custom property names and priority.
- [Edit and restore](../../rust/src/transaction.rs) share snapshot publication,
  journal preparation, working file replacement, verification and rollback
  under one document lock. A durable applied record commits the operation.
  Edit staging retains its approval and no-op checks. Restore still publishes
  the exact snapshot bytes and keeps a pre-restore snapshot.

## Consequences and limits

Checking uniqueness requires inspecting the entire document even for a target
near its start. Repeated lookups can share that cost. Structural changes may
require another traversal. ID changes refuse documents with stylesheets because
the server cannot safely rewrite arbitrary selectors. Live helper operations
have separate contracts.

The [STDIO regression](../../rust/tests/protocol_wire.rs) exercises reload,
mixed edits, validation on save and byte-exact restore. The transaction and
recovery tests cover interruption, busy documents and publication failures.
Advisory locks coordinate participating processes. They cannot prevent an
external program from replacing files.
