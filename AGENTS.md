# ChiBeChi

## Agent skills

### Issue tracker

Issues and specs live in GitHub Issues on `mohokh67/chibechi`, managed with the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

Default five-role vocabulary: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.

## Code layout

- `crates/core` (`chibechi-core`): Sample, the Platform trait, `FakePlatform`, `Monitor` (takes Samples, answers chart queries for a `TimeRange` and gives the newest Sample's Processes), `Metric` (`src/metric.rs`) and the Process queries (`src/process.rs`: `process_rows` for the table, `top_processes` for the top 5 lists, `ProcessColumn` for headers, cell text and sorting). No UI, no macOS calls.
- `crates/app` (`chibechi`): the gpui UI (`main.rs`) and `MacPlatform`, the real Platform (`src/platform.rs`). `MacPlatform` sits in the library so tests and examples can use it.
- Every macOS call goes in `MacPlatform`. The core only sees what the Platform returns.
- An unavailable value is `Value::Unavailable(reason)`, never 0. Charts get `f64::NAN` for it, which the gpui-component `LineChart` skips.
- Each metric is one `Metric` const in `crates/core/src/metric.rs`: name, one-sentence `summary` (hover tooltip), longer `explanation` (the "?" popover), `Unit` and `levels` (`None` for per-Process metrics, which have no Levels). Write values with `Metric::format`, never by hand. Pages show a metric with `metric_view::live_chart` (app); a new metric needs no new UI code. New units go in `Unit`, matching how Activity Monitor or Finder writes them.
- A resource page shows its top 5 Processes with `top_list::render(Resource::X, monitor.processes(), cx)` (app). A new Process column is a `ProcessColumn` variant (core), a `Process` field and, for a resource, a `Resource` variant.
- A group of metrics that share a page is one Sample part plus a metric enum, like `Gpu` and `GpuMetric` in `crates/core/src/gpu.rs`: `GpuMetric::ALL` gives the page's chart order, `metric()` the `Metric` (private consts), and `Monitor::gpu(metric, range)` the points. The page loops over `ALL` (`gpu_page.rs`), so a new GPU metric needs no UI code.
- Tooltips use `metric_view::plain_words_tooltip`. A table cell shows an unavailable value as "Unavailable" with `Unavailable::text()` ("Unavailable: needs the Helper") on hover, because the full text does not fit a narrow column.
- Level colors come only from `palette::level_color` (app). Its test simulates protanopia, deuteranopia and tritanopia on the light and dark backgrounds, so keep it passing when you change a color.

## macOS gotchas

- Per-Process data comes from libproc in `crates/app/src/platform/processes.rs`. Without root, `proc_listallpids`, `PROC_PIDT_SHORTBSDINFO` (name, user, parent) and `proc_pidpath` work for every Process; `proc_pid_rusage`, `PROC_PIDTASKINFO` and `PROC_PIDTBSDINFO` fail with EPERM for other users' Processes. EPERM becomes `Unavailable::NeedsHelper`.
- libproc CPU times are Mach ticks, not nanoseconds: multiply by `mach_timebase_info` (125/3 on Apple Silicon).
- `proc_pidpath(0)` fails with ESRCH: `kernel_task` has no executable file, so it is named by its short name.
- Reading ~1,000 Processes costs about 10 ms per Sample, almost all of it kernel time inside libproc (measured with a C program too), so about 1% CPU at a 1-second rate. Paths and user names are cached per Process to keep it there. Sampling runs on the main thread.
- The GPU is read without root in `crates/app/src/platform/gpu.rs`. `GpuReader` uses IOReport (private, `/usr/lib/libIOReport.dylib`): the residencies of "GPU Stats" > "GPU Performance States" > "GPUPH" give load (time not in "OFF") and clock speed, and "Energy Model" > "GPU Energy" gives power. Subscribe only to the channels you read: the "Energy Model" group also holds 5 PCIe channels of other drivers, which doubled the cost of a Sample.
- GPU clock speeds come from the device-tree property `voltage-states9` (pairs of little-endian u32: frequency in Hz, voltage). On an M6 it sits on `pmgr-child`, not `pmgr`, so it is found with a recursive `IORegistryEntrySearchCFProperty`. GPUPH lists 15 working states but the M6 table has 13 speeds; the extra states never get time, so states map to speeds by index and only a state with time needs one.
- Per-Process GPU use (`GpuTimeReader`) comes from the IORegistry: each `AGXDeviceUserClient` child of the `IOAccelerator` has `IOUserClientCreator` ("pid 583, WindowServer") and `AppUsage` (one `accumulatedGPUTime` in ns per command queue). It works for every Process without root, so the GPU column is filled for Protected Processes. The time drops when a queue ends, so use `saturating_sub`.
- The sampling thread wakes on a slow core after its 1-second sleep, where a Sample runs 4 to 5 times slower than in a hot loop (user-interactive QoS does not help). There, `GpuReader` costs about 1.5 ms and `GpuTimeReader` up to 3 ms: each `AppUsage` read is about 25 µs and there are about 90 clients. To cut that, a client whose time has not grown for 5 s (`IDLE_AFTER`) is read once in 5 s, so a client that wakes up shows up to 5 s late.

## Build gotchas

- gpui comes from `zed-industries/gpui` and gpui-component from `longbridge/gpui-kit` (the renamed gpui-component repo; the crate is still `gpui-component`), each pinned to one `rev` in the root `Cargo.toml` (ADR 0003).
- gpui-component asks for gpui `=0.3.0` from crates.io. The root `[patch.crates-io]` points every gpui crate at our pinned git rev, so there is one copy. Bump all the revs together, then check `cargo tree -d | grep gpui` prints nothing.
- `gpui_platform` must keep the `runtime_shaders` feature. This Mac has Xcode Command Line Tools only, with no `metal` compiler, so gpui's offline shader build fails without it. The shaders compile when the app starts.
- CI (`.github/workflows/ci.yml`) pins Rust in `RUST_TOOLCHAIN`, so a new release's clippy lints never break CI unasked. Bump it on purpose.
- gpui-component's theme starts in Light. `main.rs` syncs it with the system appearance when the window opens and on every change.
- The Level bands in `metric_view` sit behind a `LineChart` and assume its plot fills the chart above the x-axis gap (`TEXT_SIZE + TEXT_GAP * 4`, the chart's private `AXIS_GAP`), with `y_padding(0., 0.)` and y labels `Inside`. After a gpui-component bump, check the bands still meet the y-axis ticks.
- To confirm the app window opened, run `swift scripts/list-windows.swift chibechi` while the app runs. `screencapture` fails here: there is no Screen Recording permission.

## Testing

- Core tests drive the public API with `FakePlatform` replaying a Sample file (JSON Lines) from `crates/core/tests/fixtures/`. Record one on this Mac with `cargo run -p chibechi --example record_samples -- <file.jsonl> [count]`.
- Every Sample field after `timestamp` is `#[serde(default)]`, so a missing field reads as `Unavailable::NotRecorded`. Keep new fields defaulted so old fixtures stay valid. The same goes for new `Process` fields.
- Process tests build their Samples in code (`crates/core/tests/processes.rs`) instead of recording them: a recorded Process list holds the user's account name, Apps and home folder paths.
- The GPU fixture (`gpu.jsonl`) is recorded, then stripped with `scripts/strip-gpu-samples.py` to the System Processes of other users that used the GPU (WindowServer) plus launchd. Strip any recording that keeps Processes the same way.
- A live test must accept `Unavailable::NotReported` for GPU values: a virtual Mac, such as a CI runner, may have no GPU counters.
- `crates/app/tests/live.rs` runs the same API against `MacPlatform`.
