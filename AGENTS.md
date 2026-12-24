# ChiBeChi

## Agent skills

### Issue tracker

Issues and specs live in GitHub Issues on `mohokh67/chibechi`, managed with the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

Default five-role vocabulary: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.

## Code layout

- `crates/core` (`chibechi-core`): Sample, the Platform trait, `FakePlatform`, `Monitor` (takes Samples, records them to History when made with `Monitor::with_history`, answers chart queries for a `TimeRange` and gives the newest Sample's Processes), `History` (`src/history.rs`), `Metric` (`src/metric.rs`) and the Process queries (`src/process.rs`: `process_rows` for the table, `top_processes` for the top 5 lists, `ProcessColumn` for headers, cell text and sorting). No UI, no macOS calls.
- `crates/app` (`chibechi`): the gpui UI (`main.rs`) and `MacPlatform`, the real Platform (`src/platform.rs`). `MacPlatform` sits in the library so tests and examples can use it.
- Every macOS call goes in `MacPlatform`. The core only sees what the Platform returns.
- An unavailable value is `Value::Unavailable(reason)`, never 0. Charts get `f64::NAN` for it, which the gpui-component `LineChart` skips.
- Each metric is one `Metric` const in `crates/core/src/metric.rs`: name, one-sentence `summary` (hover tooltip), longer `explanation` (the "?" popover), `Unit` and `levels` (`None` for per-Process metrics, which have no Levels). Write values with `Metric::format`, never by hand. Pages show a metric with `metric_view::live_chart` (app); a new metric needs no new UI code. New units go in `Unit`, matching how Activity Monitor or Finder writes them.
- A resource page shows its top 5 Processes with `top_list::render(Resource::X, monitor.processes(), cx)` (app). A new Process column is a `ProcessColumn` variant (core), a `Process` field and, for a resource, a `Resource` variant.
- Tooltips use `metric_view::plain_words_tooltip`. A table cell shows an unavailable value as "Unavailable" with `Unavailable::text()` ("Unavailable: needs the Helper") on hover, because the full text does not fit a narrow column.
- Level colors come only from `palette::level_color` (app). Its test simulates protanopia, deuteranopia and tritanopia on the light and dark backgrounds, so keep it passing when you change a color.
- Settings: `Settings` and `UpdateRate` live in core (`settings.rs`, read and written as JSON). The app's `settings.rs` holds them in a gpui global with `get`, `update` and `observe`, and saves them to `~/Library/Application Support/ChiBeChi/settings.json` after each change. A damaged file falls back to the defaults as a whole. Add a new setting as a field of `Settings`: the struct-level `#[serde(default)]` keeps old files valid.
- Files kept between launches go through `support_folder::load` and `support_folder::save` (app), which handle the `~/Library/Application Support/ChiBeChi` path, missing and damaged files. Use them for any new file, or `support_folder::prepare` for one opened by its path (such as History's database).
- Version check: the rules live in core (`version_check.rs`: `VersionCheck::is_due`, `record`, `notice`); the request is `chibechi::latest_release::fetch` (app library, ureq with native-tls, so macOS's own TLS and trust store); `version_check.rs` (app) runs the loop and draws the notice in the main window. The loop wakes hourly and asks `is_due`, because timers stop while the Mac sleeps. Every attempt counts as the day's check, and a 404 (private repo, or no release yet) is not an error. Release tags must be `vMAJOR.MINOR.PATCH` or `MAJOR.MINOR.PATCH`; other tags (for example `-beta.1`) never show a notice.
- The version check is ChiBeChi's only network request, and the Settings window promises "With this off, ChiBeChi makes no network requests." Any new request (such as reverse DNS) needs its own setting, off by default, and must update that sentence.
- `sampler.rs` (app) owns the one `Monitor`, app-wide, behind a mutex (`sampler::monitor(cx).lock()`), and runs the only sampling loop: `take_sample` (Platform read plus History write) on a background thread, then `cx.notify()` on the sampler entity. Views subscribe with `sampler::observe`. The loop restarts when the update rate changes. gpui requests no frames for a hidden window, so drawing stops by itself while sampling goes on. Do not hold the lock across anything slow: the sampling thread waits for it.
- History (core, `history.rs`): one SQLite file, `~/Library/Application Support/ChiBeChi/history.sqlite` (path from `support_folder::prepare`). Tables: `samples` (every Sample, 24 h), `minutes` (1-minute averages, 30 days), `minute_processes` (each minute's top 20 Processes per `Resource`, averaged, 30 days). A metric column holds a `Value`: the number, or the `Unavailable` reason as JSON in a BLOB, so never 0 (`stored`, `read`). Averages are made in Rust, because SQL's `avg` would count a BLOB as 0. A minute is saved when the first Sample of a later minute arrives; at Quit the sampler saves the minute in progress (`History::save_minute_in_progress` from gpui's `on_app_quit`), so only a crash or Force Kill loses it. "Now" is the newest Sample's timestamp. Past the size cap, whole oldest minutes go first. Bump `SCHEMA_VERSION` with a migration for any table change. A new metric needs a column; a new `Resource` joins the top 20 by itself (`Resource::ALL`). Never add Ports, Connections or remote addresses (spec; `tests/history.rs` checks table and column names).
- Lifecycle: closing the last window does not quit; only Quit (Cmd-Q) does. `main_window::open` opens or focuses the main window; the Dock icon (`on_reopen`, only when no window is open) and Window > ChiBeChi call it. `--hidden` (`open_at_login::HIDDEN`) starts with no window. "Open at login (hidden)" writes `~/Library/LaunchAgents/io.github.mohokh67.chibechi.plist` (RunAtLoad, no KeepAlive) at each launch while on, and removes it when off.

## macOS gotchas

- Per-Process data comes from libproc in `crates/app/src/platform/processes.rs`. Without root, `proc_listallpids`, `PROC_PIDT_SHORTBSDINFO` (name, user, parent) and `proc_pidpath` work for every Process; `proc_pid_rusage`, `PROC_PIDTASKINFO` and `PROC_PIDTBSDINFO` fail with EPERM for other users' Processes. EPERM becomes `Unavailable::NeedsHelper`.
- libproc CPU times are Mach ticks, not nanoseconds: multiply by `mach_timebase_info` (125/3 on Apple Silicon).
- `proc_pidpath(0)` fails with ESRCH: `kernel_task` has no executable file, so it is named by its short name.
- Each libproc call costs kernel time, so the reader keeps calls to a minimum: one `PROC_PIDTASKALLINFO` per own Process (name, user, start time, CPU time, threads; its CPU times equal `proc_pid_rusage`'s), `proc_pid_rusage` (footprint) only for Processes that used CPU since the previous Sample (idle ones keep their footprint: measured unchanged), and only `PROC_PIDT_SHORTBSDINFO` for Processes refused before while their user is unchanged. Everything known about a PID sits in one map entry, because SipHash lookups were half the cost in debug builds. About 3.3 ms of CPU per Sample for ~1,040 Processes in a debug build; it varies 2 to 3 times with system load (P-cores versus E-cores), so compare changes A/B in one run.
- `host_statistics` (total CPU) is rate-limited per process to a few calls a second; past the limit it repeats its last answer, so the load reads as unmeasurable. Keep live tests that measure it a second apart. The 0.5 s update rate can hit it too.
- macOS's SQLite keeps the `-wal` and `-shm` files after closing (persistent WAL).
- Auto-quit tools (this Mac runs Vorssaint with Auto Quit on) send a Quit Apple Event when an app's last window closes, and ChiBeChi obeys it like Cmd-Q (`_handleAEQuit` in the stack). So "ChiBeChi quit when I closed its window" can come from outside. To test window closing here, refuse outside quits in a throwaway probe (add `applicationShouldTerminate:` to `GPUIApplicationDelegate` with `class_addMethod`) and click the close button with `performClose:`. `open <bundle>.app` on a running bundled build sends the same reopen event as a Dock icon click.

## Build gotchas

- gpui comes from `zed-industries/gpui` and gpui-component from `longbridge/gpui-kit` (the renamed gpui-component repo; the crate is still `gpui-component`), each pinned to one `rev` in the root `Cargo.toml` (ADR 0003).
- gpui-component asks for gpui `=0.3.0` from crates.io. The root `[patch.crates-io]` points every gpui crate at our pinned git rev, so there is one copy. Bump all the revs together, then check `cargo tree -d | grep gpui` prints nothing.
- `gpui_platform` must keep the `runtime_shaders` feature. This Mac has Xcode Command Line Tools only, with no `metal` compiler, so gpui's offline shader build fails without it. The shaders compile when the app starts.
- CI (`.github/workflows/ci.yml`) pins Rust in `RUST_TOOLCHAIN`, so a new release's clippy lints never break CI unasked. Bump it on purpose.
- gpui-component's theme starts in Light. `main.rs` syncs it with the system appearance when the window opens and on every change.
- The Level bands in `metric_view` sit behind a `LineChart` and assume its plot fills the chart above the x-axis gap (`TEXT_SIZE + TEXT_GAP * 4`, the chart's private `AXIS_GAP`), with `y_padding(0., 0.)` and y labels `Inside`. After a gpui-component bump, check the bands still meet the y-axis ticks.
- To confirm the app window opened, run `swift scripts/list-windows.swift chibechi` while the app runs. `screencapture` fails here: there is no Screen Recording permission.
- When the screen is locked or the display sleeps (common during long agent runs), gpui treats every window as hidden and draws nothing. CPU numbers taken then show the hidden cost only, not the cost with the window open.

## Testing

- Core tests drive the public API with `FakePlatform` replaying a Sample file (JSON Lines) from `crates/core/tests/fixtures/`. Record one on this Mac with `cargo run -p chibechi --example record_samples -- <file.jsonl> [count]`.
- Every Sample field after `timestamp` is `#[serde(default)]`, so a missing field reads as `Unavailable::NotRecorded`. Keep new fields defaulted so old fixtures stay valid. The same goes for new `Process` fields.
- Process tests build their Samples in code (`crates/core/tests/processes.rs`) instead of recording them: a recorded Process list holds the user's account name, Apps and home folder paths.
- `crates/app/tests/live.rs` runs the same API against `MacPlatform`.
- History tests (`crates/core/tests/history.rs`) record through `Monitor::with_history` to a real SQLite file in a temp folder, with Samples built in code at chosen timestamps, so 30 days take a few Samples.
- Tests never reach the internet. `crates/app/tests/latest_release.rs` points `latest_release::fetch` at a stub server on 127.0.0.1 and checks the exact request headers, so a new header fails it on purpose.
- To run the app without touching your own settings, version check file, History and LaunchAgents, start it with `HOME` set to an empty temp folder: `std::env::home_dir` reads `HOME`. Inspect its History with `sqlite3 "file:<path>?mode=ro"`.
- Slow live tests are `#[ignore]` so local runs stay fast, and CI runs them with `-- --include-ignored`. `crates/app/tests/cpu_budget.rs` (one test per file, so `getrusage(RUSAGE_SELF)` measures only it) samples for 60 s, recording to History like the app, and fails above 1% CPU. Run it with `cargo test -p chibechi --test cpu_budget -- --include-ignored`.
