# Incremental heap-buffer spans

Adapted from ProjectLeonida/mandy at pinned commit
393901a5b869de1d4dbbde8180c301e1a055bf48, `draw/heap_sweep.rs`.
`VICTORY_INDEX_HEAP_SPANS=1` opts in. The existing dense slot table and
per-pass hash join remain the default and the comparison backend.

The old pass joins every live descriptor slot into a bounding span per
host copy on every frame. The index owns one reference per copy, records
compact membership links for each slot and repairs a copy's endpoints
only when an update removes its last endpoint. Revisited parts retain
unchanged memberships until the pass finishes. Missing views are then
removed. Cleared heaps and replaced copies release their references.

The local takeover lookup is preserved: unseen slots in the part being
revisited are omitted, matching the old eager-forget table. Slots that
show a superseded window are still reread immediately. The index does not
skip refreshes, throttle streaming, widen buffer windows or change asset
quality. Refresh order was already unspecified by the old pointer hash
table. The fallback transfers snapshot owners into the deferred list as
before; the index clones one owner per resulting refresh.

Six native checks passed: two existing range checks and four new checks
covering repeated rotations, double revisits, missing/changed views,
equal-valued distinct owners, tied/shrinking endpoints, empty/extreme
ranges, takeover candidates and last-owner release. A separate BTreeMap
of slots supplies expected spans. The Windows release cross-build passed;
295 GPU/memory checks passed in each of three prepared-Proton modes:
both write trackers with the index on and a fallback control. The runner
required physical descriptor writes, payload readback, mip ordering,
coalesced readback, buffer alias and fence markers. Twenty-one rig or
measurement checks were ignored per configuration.

Five idle native component repetitions with 72,000 live slots, 4,400 copies
and one sixteenth revisited per pass measured median bookkeeping time of
0.622 ms for the old backend and 0.303 ms for the index (51% less). Each
rotation also checked equal output spans. This is about 0.32 ms in one
CPU component, not a game-wide FPS prediction. Array capacity was
4,718,640 bytes for the old backend and 5,046,920 bytes for the index;
the latter also retains a copy hash table with capacity 7,168 entries.
The old backend instead allocates its snapshot hash table each pass.
This is a CPU/allocation-churn tradeoff, not a demonstrated RAM saving.

Artifacts, baseline source/executable and runners are outside the source
tree under `/gay/gta/victory-tests/heap-index-*`. Game trial records use
`/gay/gta/victory-linux/heap-index-game-*`. This change does not establish
the cause of the longstanding facial shading artifact.

Both production switch selections passed in fresh Proton processes. The
six-minute game trial verified the indexed backend in the runtime log,
completed with no storage-read errors or memory.high/max/OOM events, and
was stopped through its exact owned scope. Its final 30 seconds averaged
10.31 FPS (9.67 FPS for frames with over 1,000 draws); peak cgroup memory
was 14.84 GiB. Captures show the bar woman, car occupants and a later boat
character with scenery. The first timed capture shows intentional credits.
The later room/face comparison was not established. Different scene
progress and memory pressure prevent attributing an overall FPS or RAM
gain to this small index.

The user reported “this was good”. The exact executable and tested flags
are preserved in `/gay/gta/victory-linux/current-build/build.json` and
`victory.exe`. The main `/gay/gta/PLAY_LINUX_HDD_CACHE.sh` now selects that
combined build, including locality, per-mip protection, the readback merge
and the opt-in index. `/gay/gta/PLAY_LINUX_HDD_LOCALITY.sh` forwards to the
same launcher. Both shell syntax and dry-run commands were checked against
the tested binary/flags, with ray tracing off and the 30 FPS cap. Previous
executables remain rollback snapshots, with earlier launcher contents
under `/gay/gta/victory-tests/launcher-consolidation-baseline`. The 30 FPS
and under-10-GB goals remain unmet.
