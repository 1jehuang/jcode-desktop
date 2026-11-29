# Wayland presentation feedback trace v1
Set `GPUI_NAV_PRESENTATION_TRACE_DIR` to a writable private directory in the native Wayland process environment. Leave `WAYLAND_DEBUG` unset. With the trace variable absent no file is opened and no presentation global is bound. Each initialized connection creates `presentation-<pid>-<unused counter>.tsv` exclusively, mode 0600. Read after normal shutdown: writes are buffered (32 KiB); abrupt process termination may lose the tail.

Headerless, tab-delimited UTF-8, decimal integers. Exact record layouts in column order:

```
unavailable
clock       clock_id  local_ns
request     ordinal   surface_id  local_ns
submitted   ordinal   surface_id  local_ns
failed      ordinal   surface_id  local_ns
skipped     ordinal   surface_id  local_ns
output      ordinal   surface_id  local_ns  output_id
presented   ordinal   surface_id  local_ns  presentation_sec  presentation_nsec  seq  refresh_ns  flags
discarded   ordinal   surface_id  local_ns
```

`local_ns` uses Linux CLOCK_MONOTONIC (-1 on read failure). Request time is sampled before queuing feedback, not at compositor receipt. Outcome time is sampled after renderer.draw returns. For compositor events local time is client dispatch time. Presentation seconds and nanoseconds are in the advertised POSIX `clock_id`; do not subtract times across clock domains. `seq` is the combined 64-bit compositor sequence, `flags` the raw protocol bitmask, `refresh_ns` the compositor's reported refresh interval (0 if unknown). Surface and output IDs are connection-local Wayland object IDs. `output` records are actual `sync_output` events, zero or more per request; absence means unknown, not output zero.

Join within one file by ordinal (starts at 1). Count only ordinals with `submitted`; reject `failed` even if compositor feedback arrives after a later commit. `presented` and `discarded` are distinct terminal outcomes. A submitted request without a terminal event is unresolved, not discarded. `skipped` denotes an uninstrumented attempt because 256 feedbacks are outstanding. Exclude from measured samples and report separately. `unavailable` means the protocol could not be bound. No roundtrips, waits, or per-frame flushes are introduced.
