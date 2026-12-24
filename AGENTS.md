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
- Memory lives in `crates/core/src/memory.rs`: `Sample.memory`, `MemoryMetric` (each with `.metric()`; the Metric consts are private there) and `Monitor::memory(MemoryMetric, range)`. Memory used is App + wired + compressed, computed in the core. Memory sizes have no Levels on purpose (macOS fills free memory with cached files); memory pressure is the Level.
- Memory pressure is the Level macOS reports (`kern.memorystatus_vm_pressure_level`), not a threshold on a percent: the kernel decides it from compressor state with hysteresis. A metric like that uses `Unit::Level` (value 0, 1, 2 for green, yellow, red; it reads as the Level's name) and shows with `metric_view::level_timeline`. `metric_view::value_card` shows a value without a chart.
- A resource page shows its top 5 Processes with `top_list::render(Resource::X, monitor.processes(), cx)` (app). A new Process column is a `ProcessColumn` variant (core), a `Process` field and, for a resource, a `Resource` variant.
- Tooltips use `metric_view::plain_words_tooltip`. A table cell shows an unavailable value as "Unavailable" with `Unavailable::text()` ("Unavailable: needs the Helper") on hover, because the full text does not fit a narrow column.
- Level colors come only from `palette::level_color` (app). Its test simulates protanopia, deuteranopia and tritanopia on the light and dark backgrounds, so keep it passing when you change a color.

## macOS gotchas

- Per-Process data comes from libproc in `crates/app/src/platform/processes.rs`. Without root, `proc_listallpids`, `PROC_PIDT_SHORTBSDINFO` (name, user, parent) and `proc_pidpath` work for every Process; `proc_pid_rusage`, `PROC_PIDTASKINFO` and `PROC_PIDTBSDINFO` fail with EPERM for other users' Processes. EPERM becomes `Unavailable::NeedsHelper`.
- libproc CPU times are Mach ticks, not nanoseconds: multiply by `mach_timebase_info` (125/3 on Apple Silicon).
- `proc_pidpath(0)` fails with ESRCH: `kernel_task` has no executable file, so it is named by its short name.
- System memory comes from `crates/app/src/platform/memory.rs`. Activity Monitor's categories: App = internal − purgeable pages, wired = wired pages, compressed = pages the compressor occupies, cached files = external + purgeable pages, all from `host_statistics64(HOST_VM_INFO64)` times `vm_kernel_page_size` (16 KB). Swap used and pressure come from the `vm.swapusage` and `kern.memorystatus_vm_pressure_level` (1, 2, 4) sysctls. All work without root.
- Activity Monitor writes its memory summary with ByteCountFormatter's `zeroPadsFractionDigits` on and `allowsNonnumericFormatting` off ("32.00 GB", "0 bytes"): that is `Unit::SystemMemorySize`. The per-Process Memory column is `Unit::MemorySize` ("32 GB", "Zero KB"). Check a new case with a Swift script that calls ByteCountFormatter.
- Reading ~1,000 Processes costs about 10 ms per Sample, almost all of it kernel time inside libproc (measured with a C program too), so about 1% CPU at a 1-second rate. Paths and user names are cached per Process to keep it there. Sampling runs on the main thread.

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
- `record_samples` saves every Process, so strip them before a fixture is committed: `jq -c "del(.processes)" raw.jsonl > crates/core/tests/fixtures/<name>.jsonl` (as for `memory.jsonl`). States a Mac cannot reach on demand, such as yellow or red memory pressure, are recorded Samples with that one field changed in the test.
- Process tests build their Samples in code (`crates/core/tests/processes.rs`) instead of recording them: a recorded Process list holds the user's account name, Apps and home folder paths.
- `crates/app/tests/live.rs` runs the same API against `MacPlatform`.
