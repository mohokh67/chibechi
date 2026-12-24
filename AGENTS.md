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
- `crates/helper` (`chibechi-helper`): the Helper (ADR 0002). The binary is the root launch daemon (`server::run`); the library holds both XPC ends so they share one format: `Client` (the app's side, used by `platform/processes.rs`), `protocol` (JSON messages and the checks on them), `PeerRequirement` (code-signing requirement), `libproc` (the usage reads the app and the Helper both make) and `config` (the one place for the bundle identifiers and the Team ID). `platform/helper.rs` (app) installs and removes the Helper with SMAppService; `helper_menu.rs` puts that in the ChiBeChi menu.
- The Helper has exactly two jobs: reading Protected Process data (`protocol::Request::ReadUsage` today) and Process Actions on Protected Processes (a new `Request` variant, #10). Add data reads to the first job; add no other job.
- Every macOS call goes in `MacPlatform` (with the libproc reads it shares with the Helper in `chibechi-helper`). The core only sees what the Platform returns.
- An unavailable value is `Value::Unavailable(reason)`, never 0. Charts get `f64::NAN` for it, which the gpui-component `LineChart` skips.
- Each metric is one `Metric` const in `crates/core/src/metric.rs`: name, one-sentence `summary` (hover tooltip), longer `explanation` (the "?" popover), `Unit` and `levels` (`None` for per-Process metrics, which have no Levels). Write values with `Metric::format`, never by hand. Pages show a metric with `metric_view::live_chart` (app); a new metric needs no new UI code. New units go in `Unit`, matching how Activity Monitor or Finder writes them.
- A resource page shows its top 5 Processes with `top_list::render(Resource::X, monitor.processes(), cx)` (app). A new Process column is a `ProcessColumn` variant (core), a `Process` field and, for a resource, a `Resource` variant.
- Tooltips use `metric_view::plain_words_tooltip`. A table cell shows an unavailable value as "Unavailable" with `Unavailable::text()` ("Unavailable: needs the Helper") on hover, because the full text does not fit a narrow column.
- Level colors come only from `palette::level_color` (app). Its test simulates protanopia, deuteranopia and tritanopia on the light and dark backgrounds, so keep it passing when you change a color.
- Process Actions (ADR 0004): the rules are `check_action` in `crates/core/src/action.rs` (Critical Process blocked, SIGKILL needs confirmation, the rest runs on a click). An `ActionRequest` comes only from `check_action` or `Confirmation::confirm`, and runs only through `Monitor::run_action`, which keeps the result in `Monitor::last_action` (a Quit stays Waiting until a later Sample shows the Process gone, or Refused after `QUIT_WAIT`). In the app, a page asks with `process_actions::request` and emits `RunAction`; `MainWindow` is the only place that calls `run_action`. A new page with Process Actions (Ports, Diagnosis) implements `EventEmitter<RunAction>` and gets a subscription in `MainWindow`.
- A Process is the same Process only with the same PID and PID version (`Process::is_same_process`). Never match, select or act on a Process by PID alone: PIDs are reused, and the PID version also changes when a Process runs another program.
- Apps (`crates/core/src/app.rs`): `apps()` puts each Process in the App of the outermost `.app` bundle of the Process macOS holds responsible for it, else of its own program; a Process with neither stands alone. `process_table` (`src/process_view.rs`) gives the rows of the By App, Tree and Flat views as `TableRow`s: a `Subject` (an App or a Process, what a row shows and what a Process Action is for) and its child rows. An App is the same App with the same bundle path (`Subject::is_same`). `check_app_action` applies the `check_action` rules to an App; `Monitor::run_action` sends an App action to each of its Processes by PID and PID version, except Quit, which goes through `Platform::quit_app` to each Process responsible for itself (the App, like Cmd-Q).

## macOS gotchas

- Per-Process data comes from libproc in `crates/app/src/platform/processes.rs` and `crates/helper/src/libproc.rs`. Without root, `proc_listallpids`, `PROC_PIDT_SHORTBSDINFO` (name, user, parent) and `proc_pidpath` work for every Process; `proc_pid_rusage`, `PROC_PIDTASKINFO` and `PROC_PIDTBSDINFO` fail with EPERM for other users' Processes. EPERM becomes `Unavailable::NeedsHelper`, and the reader sends all those PIDs to the Helper in one request per Sample. Whatever the Helper does not give stays `NeedsHelper` (Limited Mode). After a failure the `Client` waits 10 s before it asks again, and it waits at most 500 ms for a reply, because sampling runs on the main thread.
- `xpc_connection_set_peer_code_signing_requirement` returns an error for a requirement it cannot parse and then checks nothing at all, so both ends close the connection on any error from it (`ConnectionRef::require`). A caller that fails the requirement gets no reply: the Helper gets "Peer Forbidden" and cancels, and the caller sees "Connection interrupted" (`ClientError::Closed`).
- The Team ID comes from `CHIBECHI_TEAM_ID` at build time (`config::TEAM_ID`). Without it the Helper exits at start and the app never asks it, so every local `cargo` build runs in Limited Mode. Only `scripts/bundle-app.sh` builds a copy that can use the Helper.
- SMAppService registers a daemon only from inside a signed `.app` that holds `Contents/Library/LaunchDaemons/<label>.plist`; from `cargo run` the status is "not found". Never register or install the Helper on a development Mac from an agent session: the manual steps are in `docs/release-checklist.md`.
- The Helper exits when its last caller leaves, so an updated Helper takes effect at the next launch. Still bump `protocol::VERSION` when a message changes shape.
- libproc CPU times are Mach ticks, not nanoseconds: multiply by `mach_timebase_info` (125/3 on Apple Silicon).
- `proc_pidpath(0)` fails with ESRCH: `kernel_task` has no executable file, so it is named by its short name.
- Reading ~1,000 Processes costs about 10 ms per Sample, almost all of it kernel time inside libproc (measured with a C program too), so about 1% CPU at a 1-second rate. Paths are cached per PID version and user names per user ID to keep it there. Sampling runs on the main thread.
- The PID version comes from `proc_pidinfo` flavor 17 (`PROC_PIDUNIQIDENTIFIERINFO`, private, struct `proc_uniqidentifierinfo`). It works for every Process without root and costs about 0.2 ms for all of them. The reader reads it before and after a Process's other details; if the two differ, the Process changed hands mid-read and its PID version is unavailable for that Sample.
- Signals go through `proc_signal_with_audittoken` (`libproc.h`) with the PID in audit token slot 5 and the PID version in slot 7. The kernel checks both as it delivers the signal and returns the errno value: ESRCH when the PID version no longer matches, EPERM for another user's Process, EINVAL for signal 0. Plain `kill()` would race with PID reuse.
- A Suspended Process has `pbsi_status == SSTOP` in its short BSD info. A Process that has ended but is not yet reaped (a zombie) has no short info, so it is not listed.
- Host CPU ticks (`HOST_CPU_LOAD_INFO`) arrive in bursts, with gaps of up to about a second, so two Samples taken close together may measure no CPU load.
- macOS kills a copy of one of its own programs (such as `/bin/sleep`) run from another folder until the copy is signed again with `codesign --force --sign -`.
- The responsible PID comes from the private `responsibility_get_pid_responsible_for_pid` (libSystem), the start time from `PROC_PIDTBSDINFO`; both fail with EPERM for other users' Processes. macOS keeps a responsible PID after that Process ends, so `apps()` links a Process to it only when the Process with that PID started at or before it. Never order Processes by PID version: `exec` raises it, but keeps the start time.
- App Quit uses `NSRunningApplication::terminate` (objc2-app-kit), the quit Apple event Cmd-Q sends; it needs no permission. The object names the App through LaunchServices, so `quit_app` checks the PID version after making it. A Process in a bundle that macOS does not run as an App gets SIGTERM instead.
- `/bin/sh` runs another shell at once (one more `exec`, so one more PID version). Tests that wait for a PID version change copy `/bin/bash` instead.

## Build gotchas

- gpui comes from `zed-industries/gpui` and gpui-component from `longbridge/gpui-kit` (the renamed gpui-component repo; the crate is still `gpui-component`), each pinned to one `rev` in the root `Cargo.toml` (ADR 0003).
- gpui-component asks for gpui `=0.3.0` from crates.io. The root `[patch.crates-io]` points every gpui crate at our pinned git rev, so there is one copy. Bump all the revs together, then check `cargo tree -d | grep gpui` prints nothing.
- `gpui_platform` must keep the `runtime_shaders` feature. This Mac has Xcode Command Line Tools only, with no `metal` compiler, so gpui's offline shader build fails without it. The shaders compile when the app starts.
- CI (`.github/workflows/ci.yml`) pins Rust in `RUST_TOOLCHAIN`, so a new release's clippy lints never break CI unasked. Bump it on purpose.
- gpui-component's theme starts in Light. `main.rs` syncs it with the system appearance when the window opens and on every change.
- The Level bands in `metric_view` sit behind a `LineChart` and assume its plot fills the chart above the x-axis gap (`TEXT_SIZE + TEXT_GAP * 4`, the chart's private `AXIS_GAP`), with `y_padding(0., 0.)` and y labels `Inside`. After a gpui-component bump, check the bands still meet the y-axis ticks.
- To confirm the app window opened, run `swift scripts/list-windows.swift chibechi` while the app runs (`ChiBeChi` for the bundled app, whose window owner is its bundle name). `screencapture` fails here: there is no Screen Recording permission.

## Testing

- Core tests drive the public API with `FakePlatform` replaying a Sample file (JSON Lines) from `crates/core/tests/fixtures/`. Record one on this Mac with `cargo run -p chibechi --example record_samples -- <file.jsonl> [count]`.
- Every Sample field after `timestamp` is `#[serde(default)]`, so a missing field reads as `Unavailable::NotRecorded`. Keep new fields defaulted so old fixtures stay valid. The same goes for new `Process` fields.
- Process tests build their Samples in code (`crates/core/tests/processes.rs`) instead of recording them: a recorded Process list holds the user's account name, Apps and home folder paths.
- `crates/app/tests/live.rs` runs the same API against `MacPlatform`. Its Process Action tests act only on child Processes they start (the `Child` guard ends them on drop), never on other Processes.
- `FakePlatform` records every Process Action it ran (`ran_actions()`, reached with `Monitor::platform()`) and refuses a target that is not in the newest replayed Sample, as the real Platform does. Apps it asked to quit are in `quit_apps()`.
- App grouping, the three views and App actions are tested in `crates/core/tests/apps.rs`. The live App Quit test acts only on an App it builds and opens itself (`TestApp`, a stay-open AppleScript App from `osacompile -s`, ended on drop). Its quit handler leaves a file, which a signal would not, so the test proves the quit Apple event arrived.
- `crates/helper/src/connection_tests.rs` runs the Helper and the `Client` over real XPC inside the test program, on an anonymous listener, so nothing is installed. It gets the test program's own designated requirement from `codesign`, to have one requirement that passes and one (another Team ID) that fails. Protocol and requirement rules are tested at the library's public API (`crates/helper/tests/`).
