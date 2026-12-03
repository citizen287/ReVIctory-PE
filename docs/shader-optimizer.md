# Offline shader optimisation campaigns

`scripts/optimize_shaders.py` selects the largest compute pipeline spans from
an existing profile, finds their exported `<16-digit shader hash>.bc` files,
and runs a configured compiler optimisation recipe. It assembles and validates
both the original and candidate containers. There is no game launch, shader
cache modification, or automatic installation.

The translator already optimises its intermediate code: dead instructions,
integer constants, repeated expressions and loads, loop invariants and some
redundant barriers (`emit/bitcode/opt.rs`). This tool automates selection and
candidate generation around additional compiler passes; it does not invent
an equivalent faster algorithm for every shader.

## Inputs and execution

Use a completed dispatch timing log (below), or pipeline profile JSON containing `intervals`, each with `frames` and
`passes` entries containing `name` and `ms`. Only complete `[compute HASH]`
names are selected. Graphics pipelines contain several stages and their time
cannot be attributed to just one of those shaders. Means are weighted by
interval frame count; missing contributions in a truncated top-N profile are
counted as zero, so the result can underestimate cost. These are spans between
pipeline bindings, including surrounding work, rather than isolated dispatch
measurements.

Provide previously exported DXIL bitcode outside the repository, named by the
profile's shader hash. The tool does not scan the game's archives. Ambiguous
duplicate inputs and missing files are reported instead of guessed.

The tools JSON contains `path_style` (`native`, or `wine-z` for Linux paths
passed through Wine's Z drive) and a `commands` object. Each command is an
argument array, executed without a shell, in this order:

| Command | Placeholders | Required result |
| --- | --- | --- |
| `assemble_original` | `{input}`, `{original}` | Assemble original bitcode into a container |
| `validate_original` | `{original}` | Validator exits zero |
| `optimize` | `{input}`, `{bitcode}` | Write optimised bitcode |
| `assemble` | `{bitcode}`, `{candidate}` | Assemble candidate container |
| `validate` | `{candidate}` | Validator exits zero |

Use trusted compiler tools and genuine validators. Commands are executable
configuration; the script does not sandbox a compiler. All four placeholders
are available to every command. Additional literal braces must be doubled.
Each invocation has a timeout and saves its combined output beside the
candidate. A zero exit without the expected nonempty output is a failure.

For the locally installed GDK, the existing PC DXC adapter can run optimizer
passes, the PC compiler adapter assembles bitcode, and the validator adapter
checks the resulting DXIL. Set `VICTORY_DXC` and `VICTORY_DXIL` to those installed
DLLs in the adapter's environment; on Linux use a prepared Proton prefix and
HDD-backed home, cache and temporary directories. Keep SDK binaries, command configurations containing
local paths, all exported code, and campaign outputs outside the repository.

```text
python scripts/optimize_shaders.py PROFILE.json BITCODE_DIR NEW_OUTPUT_DIR --tools TOOLS.json --min-ms 1 --limit 4
python scripts/optimize_shaders.py DISPATCH.log BITCODE_DIR NEW_OUTPUT_DIR --tools TOOLS.json --rank dispatch --min-ms 1
python -m unittest discover -s tests -p 'test_optimize_shaders.py'
```

The default selects up to four compute pipelines with at least 1 ms attributed
per frame. `--rank dispatch` instead uses sample-count-weighted mean command
time, useful with sparse sampling whose unscaled time/frame is a lower bound.
It requires dispatch sample statistics and also reports the observed maximum
and count. Periodic sampling can miss uncommon or phase-correlated workloads;
none of these rankings establishes the total cost of every shader. The output directory must be new, outside this repository and
separate from the input directory. Work is sequential to bound compiler memory.
Reports record the exact recipe, source/profile/candidate SHA-256 identities,
input and output sizes, compiler exits and failures.

## Acceptance

`validated candidate` means the configured validators accepted both containers.
It does **not** establish matching pixels, correct memory effects, or improved
GPU time. Smaller bytecode is not evidence of higher FPS. Every result remains
`approved: false`, with correctness unestablished and performance unmeasured.

Before installing a candidate, compare its GPU outputs and side effects with
the original across representative inputs, then measure matched workloads
with GPU timestamps after warm-up. Keep compiler/driver settings and resource
bindings identical. Synthetic comparisons cannot prove correctness for all
possible title inputs; visual checks and scene-transition checks remain needed.
The tool deliberately leaves that acceptance step separate from compilation.

## Local verification

The 16 campaign tests pass with synthetic compiler processes, including failure
at every stage, missing and ambiguous inputs, timeouts, changed inputs, weighted
selection, and output location/overwrite checks. These test orchestration, not
the proprietary compiler's correctness.

A separate offline run used the installed GDK PC compiler and validator on four
previously exported compute shaders selected from the existing profile. All four
original and candidate containers validated. One candidate's bitcode shrank and
three grew; neither outcome establishes GPU performance. No game was launched,
no cache entry was replaced, and the approved executable's checksum is unchanged.
GPU semantic comparisons and performance measurements for these candidates have
not been performed.

## Narrowing live attribution

Build with `--features dispatch-times` for bounded timing without the rest of
diagnostics (full diagnostics builds also contain it). Set
`VICTORY_DISPATCH_TIMES=1`. This places a
timestamp immediately before and after each direct Dispatch and compute
ExecuteIndirect command, excluding the surrounding setup, copies and barriers.
`VICTORY_DISPATCH_TIMES_FILTER` optionally selects comma-separated, complete
16-digit shader hashes; unset selects all. Invalid filters select none.
Sampling defaults to one request out of 64, independently per pipeline and
direct/indirect kind. `VICTORY_DISPATCH_TIMES_EVERY` accepts 1 through 4096;
1 measures every request and can strongly perturb indirect workloads. Sample
stream metadata is bounded to 128 keys. Sparse contributions are not scaled
up as estimates of total GPU time. Logs and optimizer reports retain the sample
rate and intentionally omitted count separately from dropped samples.

Each host command-list recording owns its query indices until reset. Completion
is noted by the existing post-fence readback path; mapped timestamps are read
only at reset, after every submission of that recording finished. Abandoned
recordings and recordings noted as completed more than once are discarded.
The pool has at most 64 recording buffers, each with 64 timestamp pairs. Pool
or per-recording exhaustion skips samples while leaving dispatches intact;
the log includes skipped and discarded counts. The readback allocations usually
occupy 4 MiB in total at this bound, excluding driver/query metadata.

The report separates direct and indirect commands and gives completed sample
counts, average and maximum span, and the completed time divided by the frame
interval. Retirement delays can move samples to a later interval. Timestamps
and query resolves perturb GPU overlap, and an indirect span covers the entire
ExecuteIndirect command. These measurements narrow the attribution; they are
not baseline FPS or proof of a shader's arithmetic cost alone. Ordinary builds
contain none of these additional hooks.

A dense full-diagnostics game trial was stopped early after 260 seconds. Some
intervals fell below 1 FPS, and the 16.5 GiB soft memory ceiling recorded 3,321
events. Full diagnostics, memory pressure and timestamp/resolve overhead
confound that run; it is not evidence of normal shader execution cost. The
normal executable was restored. This prompted sparse sampling and the separate
minimal build feature above; the dense results are not used to accept a shader
candidate.

The subsequent five-minute sparse run used the minimal build feature, the
approved settings and one-in-64 sampling of the four suspected compute
pipelines. It completed with a 15.492 GiB memory peak and no memory.high/max/OOM
events. There were no pool/capacity skips or discarded query results; 69,962
requests were intentionally not sampled. The command-cost selector identified
a direct shader at 4.581 ms mean (28 samples, maximum 8.925 ms) and an indirect
shader at 3.618 ms mean (519 samples, maximum 325.909 ms). The latter includes
many nearly empty executions and rare long ones: command timing includes
resource-access stalls and does not identify arithmetic as the cause.

This is a target-selection result, not an optimisation gain or a matched FPS
comparison. Periodic sampling can miss phase-correlated work. The run remained
short of the 30 FPS/10 GB targets. All six timing/filter/lifecycle/fence checks
passed on the physical GPU in each of the enabled and disabled configurations.
The game was stopped and both the main and ordinary release executable restored
to the approved build. The original/candidate GPU output and timing comparisons
remain outstanding. Runtime evidence is in
`/gay/gta/victory-linux/dispatch-times-sparse-game-summary.json` and sibling
profile/log files, outside the repository.
