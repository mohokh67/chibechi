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
- The CPU page's data lives in `crates/core/src/cpu.rs`: `Sample.cpu.clusters` (each `CpuCluster` with its `CpuCore`s, clock speed and top speed), the user/system split, `LoadAverage` and CPU power, read with `Monitor::cpu(CpuDetail, range)`, `cpu_clusters()`, `cluster_clock_speed(index, range)` and `load_average()`. Clock speed and load average have no fixed Levels: `CpuCluster::clock_speed_metric()` scales them to the cluster's top speed and `Monitor::load_average_metric()` to the core count.
- Besides `live_chart`, `metric_view` has `value_rows` (several current values of one metric, such as the load average) and `level_bars` (one bar per part, such as each core). Cards are keyed by `metric.name`, so wrap repeated cards (one per cluster) in a parent with its own ID.
- A resource page shows its top 5 Processes with `top_list::render(Resource::X, monitor.processes(), cx)` (app). A new Process column is a `ProcessColumn` variant (core), a `Process` field and, for a resource, a `Resource` variant.
- Tooltips use `metric_view::plain_words_tooltip`. A table cell shows an unavailable value as "Unavailable" with `Unavailable::text()` ("Unavailable: needs the Helper") on hover, because the full text does not fit a narrow column.
- Level colors come only from `palette::level_color` (app). Its test simulates protanopia, deuteranopia and tritanopia on the light and dark backgrounds, so keep it passing when you change a color.

## macOS gotchas

- Per-Process data comes from libproc in `crates/app/src/platform/processes.rs`. Without root, `proc_listallpids`, `PROC_PIDT_SHORTBSDINFO` (name, user, parent) and `proc_pidpath` work for every Process; `proc_pid_rusage`, `PROC_PIDTASKINFO` and `PROC_PIDTBSDINFO` fail with EPERM for other users' Processes. EPERM becomes `Unavailable::NeedsHelper`.
- libproc CPU times are Mach ticks, not nanoseconds: multiply by `mach_timebase_info` (125/3 on Apple Silicon).
- `proc_pidpath(0)` fails with ESRCH: `kernel_task` has no executable file, so it is named by its short name.
- Reading ~1,000 Processes costs about 10 ms per Sample, almost all of it kernel time inside libproc (measured with a C program too), so about 1% CPU at a 1-second rate. Paths and user names are cached per Process to keep it there. Sampling runs on the main thread.
- CPU data needs no root (`crates/app/src/platform/cpu/`). Per-core ticks come from `host_processor_info`, in CPU number order. macOS adds ticks in bursts up to about 0.9 s apart, so a load over a shorter time can read "not measured yet"; live tests wait 1 s.
- Clusters come from the IORegistry `IODeviceTree:/cpus` (`cluster-id`, `cluster-type`, `logical-cpu-id`). An M6 performance cluster holds "P" and "M" cores, so only an all-"E" cluster is efficiency. Each kind's speed table is `voltage-states1-sram` (efficiency) or `voltage-states5-sram` (performance) on the `AppleARMIODevice` that has it ("pmgr-child" on an M6), in Hz through M3 and kHz from M4.
- Clock speed is IOReport "CPU Stats" / "CPU Complex Performance States" residency per cluster channel ("EACC", "PACC0"; skip the `_CPM` ones): every state but IDLE, DOWN and OFF is one speed of the table, slowest first. A cluster that rested the whole time reads `Unavailable::Resting`.
- CPU power is the IOReport "Energy Model" channel ending in "CPU Energy". On an M6 with macOS 27.3 there is none (only GPU and PCIe energy), so CPU power reads "this Mac does not report it". The "PMP" / "Energy" channels there are power histograms (event counts per watt bucket, about 4.4 kHz while a cluster is powered), not energy counters, so ChiBeChi does not use them.

## Build gotchas

- gpui comes from `zed-industries/gpui` and gpui-component from `longbridge/gpui-kit` (the renamed gpui-component repo; the crate is still `gpui-component`), each pinned to one `rev` in the root `Cargo.toml` (ADR 0003).
- gpui-component asks for gpui `=0.3.0` from crates.io. The root `[patch.crates-io]` points every gpui crate at our pinned git rev, so there is one copy. Bump all the revs together, then check `cargo tree -d | grep gpui` prints nothing.
- `gpui_platform` must keep the `runtime_shaders` feature. This Mac has Xcode Command Line Tools only, with no `metal` compiler, so gpui's offline shader build fails without it. The shaders compile when the app starts.
- CI (`.github/workflows/ci.yml`) pins Rust in `RUST_TOOLCHAIN`, so a new release's clippy lints never break CI unasked. Bump it on purpose.
- gpui-component's theme starts in Light. `main.rs` syncs it with the system appearance when the window opens and on every change.
- The Level bands in `metric_view` sit behind a `LineChart` and assume its plot fills the chart above the x-axis gap (`TEXT_SIZE + TEXT_GAP * 4`, the chart's private `AXIS_GAP`), with `y_padding(0., 0.)` and y labels `Inside`. After a gpui-component bump, check the bands still meet the y-axis ticks.
- Measure the CPU budget in a release build: a debug build draws about 10 times slower (the CPU page took about 10% CPU in debug and about 1.3% in release). Each live chart on a page adds drawing work every second.
- To confirm the app window opened, run `swift scripts/list-windows.swift chibechi` while the app runs. `screencapture` fails here: there is no Screen Recording permission.

## Testing

- Core tests drive the public API with `FakePlatform` replaying a Sample file (JSON Lines) from `crates/core/tests/fixtures/`. Record one on this Mac with `cargo run -p chibechi --example record_samples -- <file.jsonl> [count]`.
- Every Sample field after `timestamp` is `#[serde(default)]`, so a missing field reads as `Unavailable::NotRecorded`. Keep new fields defaulted so old fixtures stay valid. The same goes for new `Process` fields.
- Process tests build their Samples in code (`crates/core/tests/processes.rs`) instead of recording them: a recorded Process list holds the user's account name, Apps and home folder paths.
- `crates/app/tests/live.rs` runs the same API against `MacPlatform`.
