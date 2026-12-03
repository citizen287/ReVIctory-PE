# Completed-resource cleanup worker

This candidate is shelved. The complete implementation is archived at
`/gay/gta/victory-tests/retirement-worker.patch`, with its executable at
`/gay/gta/victory-tests/retirement-worker-ab-candidate.exe` (`4348b083`).
The active source and release executable were restored to the approved
baseline; the main HDD launcher still selects `7a49e49a`. The switch below
applies only to the archived candidate.

The disabled-control trace from 2026-12-02 contained retirement destruction
stalls up to 127 ms. Batches of at most 65,536 objects accounted for 3,397 ms
of the 3,646 ms of destruction logged in operations lasting at least 5 ms.
These are censored operation totals, not additive frame-time measurements.

Jaxe's background reaper motivates moving destruction off the relay. This
candidate leaves eligibility selection on the existing caller: GPU fence
completion and the retirement safety lag are unchanged. Only the vector of
already-eligible objects can move to `victory-reap`. There is no duplicate
reference filtering and no extra COM release work on descriptor writers.

The worker admits exactly one outstanding batch, including a batch waiting
to begin. A busy worker returns ownership for destruction on the caller.
Empty batches, batches over 65,536 objects, and critical commit pressure
also use the inline path. Critical pressure waits for an outstanding batch
before releasing the current one. Thread creation failure falls back inline.
Destructors run outside both the retirement-shard and worker-state locks.

The object-count limit bounds queue entries; it does not bound the backing
resources' sizes. A vector may reserve more space than its live entries.
The worker can prolong those resources' lifetime by scheduling/destruction
latency. Runtime memory measurements remain necessary, even with one batch
and the critical-pressure fallback. No quality, mip, model, shader or
resolution setting changes.

Seven native checks passed: backlog rejection retains ownership; repeated
handoffs and shutdown release every batch; callbacks execute on the worker;
panic disables further admission without trapping waiters; rejected payloads
remain undestroyed; pressure waits for completion; poisoned state recovers.
All 304 selected GPU/memory checks passed in three configurations: worker
enabled with guards, enabled with page-write tracking, and disabled with
guards. The physical worker fixture read eight complete 64 KiB payloads
through real GPU copies/fences and required release-thread identities to
match actual handoff decisions. Both enabled configurations executed all
eight on the worker; the disabled configuration executed all eight inline.

The runtime candidate is built with the existing lightweight `ab` feature.
`VICTORY_AB=8,VICTORY_BURY_ASYNC` alternates modes in one game process. The
built-in phase report excludes the first second after each switch. This
reduces launch-to-launch driver-accounting differences, but adjacent phases
can still show different cameras and draw counts. Intro/credit FPS cannot
prove 3D rendering performance.

Runtime evidence goes outside the source tree under
`/gay/gta/victory-linux/retirement-worker-ab-game-*`. Game-free test logs are
under `/gay/gta/victory-tests/retirement-worker-*`, with the physical runs
under `/gay/gta/build-tools/view-tree-runtime-tests/retirement-worker-*`.

## Runtime result

The bounded six-minute A/B run ended normally at its test deadline. Its
service and exact game scope were verified inactive. No logged errors,
max-limit events or OOM events were recorded. Detailed characters rendered
in the middle capture; this is a limited visual check, not proof of every
cutscene's fidelity.

The last slow-destruction message reported 1,192 handoffs, 15 busy fallbacks
and 11,277 critical-pressure fallbacks. Only two logged destructions over
5 ms ran on the worker: 6.891 and 5.043 ms. Peak scope memory was 16.502 GiB,
with 8,855 memory-high events. Memory pressure disabled the worker for most
of the heavier rendering period. Differences between later A/B phases
cannot be called a worker FPS gain when those phases fell back inline.

This did not establish a material improvement under the requested RAM
constraints, so it was not promoted. The evidence points to reducing
memory/driver allocation pressure before trying this deferral again. The
full phase reports and counters are in
`/gay/gta/victory-linux/retirement-worker-ab-game-summary.json`.
