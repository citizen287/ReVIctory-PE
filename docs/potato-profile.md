# Current Potato Edition profile

This records the settings of the tested Linux/HDD working configuration.
They are explicit launcher choices, not a claim that every experimental
library default is enabled. Ray tracing is off, the maximum frame rate is
30, and the Series S rendering/output sizes are 720p/1080p.

- `VICTORY_INDEX_HEAP_SPANS=1`
- `VICTORY_BAKE_MIXED_MIPS=1`
- `VICTORY_RELAY_MERGE_AVX2=1`
- `VICTORY_DSTORAGE_LOCALITY=1`
- `VICTORY_KEEP_GPU_WRITTEN=1`
- `VICTORY_BUFFER_CREATE_READ_LOCK=1`
- `VICTORY_TEXTURE_BEST_FIT=1`
- `VICTORY_DSTORAGE_ARCHIVE_BORROW=0`
- `VICTORY_DSTORAGE_ARCHIVE_MAP=1`
- `VICTORY_DSTORAGE_READ_TIMING=1`
- `VICTORY_CARD_METER_PIPELINES=0`
- `VICTORY_INPLACE=0`
- `VICTORY_COPY_STORAGE_STATS=1`
- `VICTORY_CARD_CPU_HEAP=0`
- `VICTORY_WINDOW_KB=4096`
- `VICTORY_MENU_FPS=30`
- `VICTORY_HEAP_HOOKS=1`
- `VICTORY_SYNC_FINE=0`
- `VICTORY_WIDE_CHUNK=4`
- `VICTORY_LARGE_TEXTURE_FIRST=1`
- `VICTORY_POOL_STATS=1`
- `VICTORY_POOL_SMALL=1`
- `VICTORY_POOL_SMALL_APART=1`
- `VICTORY_DSTORAGE_READ_AHEAD_KB=64`
- `VICTORY_DSTORAGE_SHARED_READ_AHEAD=1`
- `VICTORY_NATIVE_PAGE_VIEWS=1`
- `VICTORY_LEVELS_ON_DEMAND=0`
- `VICTORY_RETIRE_BATCH=0`

The measured machine uses `VICTORY_SOFT_VIEWS=copies` and the prepared
Wine view-mapping runtime. It keeps the same 17 GiB hard / 16.5 GiB soft
limits, swap disabled and a 2 GiB host reserve. This is a guardrail for the
current test, not the target memory footprint. Under 10 GB remains a goal.

See the main README for hardware, measured rates and visual limitations.
