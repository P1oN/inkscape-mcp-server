# Architecture decision records

These records explain implemented architecture decisions. Detailed milestones and test evidence live in
[history](../history/README.md); current behavior and unfinished work live in the
[handoff](../AGENT_HANDOFF.md) and [backlog](../RUST_NEXT_PLAN.md).

| Decision | Status |
| --- | --- |
| [Native Rust runtime and tooling](native-rust-runtime.md) | Accepted; Python removal stages 1–7 merged in PR #9 |
| [Owned managed GUI and guarded edits](managed-gui-ownership.md) | Accepted; bounded integration remains experimental |
| [Shared vector guidance and explicit advisory roles](editable-vector-authoring.md) | Accepted; authoring merged in PR #9 |
| [Identity and publication in headless edits](headless-document-integrity.md) | Implemented in the Rust server |
| [Consistent reports and file delivery](reports-and-delivery.md) | Implemented in the Rust server |

For a new architectural change, record context, decision, consequences, validation limits and
links to the implementation. Keep execution logs and completed task checklists in history.
