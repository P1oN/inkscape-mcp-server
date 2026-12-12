# SVG edit and retention audit, 2026-12-12

**Preview processes took 81.6–89.4% of edit wall time** across three workloads
on the local release-mode binary at `d88b24d`. Pruning left all 42 PNGs on disk.

## Headless baseline

Each row used a fresh macOS server with an isolated workspace, `per_call`
rendering and live mode off. An MCP STDIO client alternated the fill of
rectangle `r0` between blue and red in a 256 × 256 SVG. Each pair contained
one `set_fill` edit and an identical repeat. All 21 edits returned two
previews. Repeats preserved the working hash and snapshot count.

| Rectangles | SVG bytes | Pairs | Init / open ms | Edit median ms | Repeat median ms | Preview share | Max sampled RSS KiB |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 100 | 7,151 | 10 | 16.43 / 24.04 | 625.12 | 1.18 | 89.4% | 23,104 |
| 10,000 | 742,085 | 6 | 15.64 / 26.44 | 995.72 | 13.75 | 85.5% | 83,984 |
| 40,000 | 3,023,567 | 5 | 15.32 / 60.24 | 2,497.17 | 55.84 | 81.6% | 230,144 |

Preview share divides total `operation_preview_process` time, including startup
and waiting, by total edit time. Medians include the first call. Server RSS was
sampled after each pair, excluding renderer memory and transient peaks.

At `d88b24d`, `main.rs` serializes headless calls. Under the document lock,
`style::apply` uses `transaction::apply_dom` to parse the SVG and compare full
DOM serializations. A no-op stops there. A change validates the SVG, persists
intent, renders the before image, snapshots the old SVG and journals both
hashes. After atomic replacement, the server renders the after image, checks
the journal and working hash, then commits the Operation Record. Recovery
can restore the verified snapshot and stops on an unexpected working hash.

### Explicit pruning

One `prune_snapshots` call per document with `INKSCAPE_MCP_SNAPSHOT_HARD_MAX_N=4`
left four snapshots and four Operation Records in every case. Source and
working SVG hashes stayed unchanged across pruning.

| Rectangles | Prune ms | Snapshot SVG bytes before → after | PNGs left | PNGs beyond four pairs |
| --- | --- | --- | --- | --- |
| 100 | 13.42 | 71,861 → 28,760 | 20 | 12 |
| 10,000 | 11.56 | 4,452,705 → 2,968,496 | 12 | 4 |
| 40,000 | 11.24 | 15,117,991 → 12,094,424 | 10 | 2 |

Commit `8b83f43` checks the 10,000-entry and encoded-size limits before
publishing a snapshot and records preview SHA-256 values. Cleanup checks
both snapshot and operation references, verifies unshared PNGs by path and
digest, and budgets 256 MiB of preview reads per pass. Old PNGs without
proof of ownership remain untouched. These measurements precede the fix.

## Synthetic live reads

One server and file helper completed 90,667 rounds of `live_get_selection`,
`live_get_active_document` and `live_inspect_objects` in 72 seconds. The
11-object fixture retained its fingerprint. We discarded ten of 73 RSS samples
for warm-up and compared the next 15 with the last 15. Median RSS went
from 17,936 to 17,376 KiB for the server and 6,384 to 6,240 KiB for the
helper. The loop excluded GUI sessions, D-Bus, mutations and heap profiling.

## Next experiments

1. Compare `per_call` with the existing shell renderer on identical edits.
   Check preview pixels, working hashes, journal recovery and failure fallback.
2. For edits that can share one undo step, compare separate calls with
   `apply_edits`. Measure render count, latency and snapshot bytes.
3. Profile overlapping DOM and SVG buffers on the largest input, sampling
   the server and renderer separately during each phase.
