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
- Limited Mode: `Monitor::data_mode()` (core, `data_mode.rs`) says Full data or Limited Mode from the newest Sample: Limited while a value the Helper fills (`needs_helper` there: path, CPU, memory, threads) is `Unavailable::NeedsHelper`, or there is no Process list. It is never a setting. Add a value to `needs_helper` only when the Helper gives it, or the indicator stays in Limited Mode with the Helper installed. A value the Helper does not give may stay `NeedsHelper`. Show every unavailable value with `limited_mode::unavailable(id, label, reason, mode, cx)` (app): it links to the install step only when `DataMode::links_to_install` says so (a `NeedsHelper` value in Limited Mode); with the Helper in use it stays plain text, and the "Full data" summary never claims that no value is missing. `limited_mode::install_link` is the same link for any label; both dispatch `InstallHelper`, declared once in `main.rs` (a second `actions!` declaration of it panics at startup). `limited_mode::indicator` is the sidebar footer.
- Onboarding: `onboarding.rs` (app) opens a gpui-component `Dialog` on the first launch, from `MainWindow::new` through `window.defer`, because dialogs live in the window's `Root`, which does not exist yet there. `Settings::onboarding_seen` records the answer; a launch with the Helper already giving full data counts as answered.
- Level colors come only from `palette::level_color` (app). Its test simulates protanopia, deuteranopia and tritanopia on the light and dark backgrounds, so keep it passing when you change a color.
- Settings: `Settings` and `UpdateRate` live in core (`settings.rs`, read and written as JSON). The app's `settings.rs` holds them in a gpui global with `get`, `update` and `observe`, and saves them to `~/Library/Application Support/ChiBeChi/settings.json` after each change. A damaged file falls back to the defaults as a whole. Add a new setting as a field of `Settings`: the struct-level `#[serde(default)]` keeps old files valid.
- Files kept between launches go through `support_folder::load` and `support_folder::save` (app), which handle the `~/Library/Application Support/ChiBeChi` path, missing and damaged files. Use them for any new file.
- Version check: the rules live in core (`version_check.rs`: `VersionCheck::is_due`, `record`, `notice`); the request is `chibechi::latest_release::fetch` (app library, ureq with native-tls, so macOS's own TLS and trust store); `version_check.rs` (app) runs the loop and draws the notice in the main window. The loop wakes hourly and asks `is_due`, because timers stop while the Mac sleeps. Every attempt counts as the day's check, and a 404 (private repo, or no release yet) is not an error. Release tags must be `vMAJOR.MINOR.PATCH` or `MAJOR.MINOR.PATCH`; other tags (for example `-beta.1`) never show a notice.
- The version check is ChiBeChi's only network request, and the Settings window promises "With this off, ChiBeChi makes no network requests." Any new request (such as reverse DNS) needs its own setting, off by default, and must update that sentence.
- `MainWindow::sample_every` is the only sampling loop. It restarts when the update rate changes. It calls `cx.notify()` after every Sample on purpose: gpui requests no frames for a hidden window (minimized, fully covered, app hidden, display asleep), so drawing stops by itself while sampling goes on.

## macOS gotchas

- Per-Process data comes from libproc in `crates/app/src/platform/processes.rs` and `crates/helper/src/libproc.rs`. Without root, `proc_listallpids`, `PROC_PIDT_SHORTBSDINFO` (name, user, parent) and `proc_pidpath` work for every Process; `proc_pid_rusage`, `PROC_PIDTASKINFO` and `PROC_PIDTBSDINFO` fail with EPERM for other users' Processes. EPERM becomes `Unavailable::NeedsHelper`, and the reader sends all those PIDs to the Helper in one request per Sample. Whatever the Helper does not give stays `NeedsHelper` (Limited Mode). After a failure the `Client` waits 10 s before it asks again, and it waits at most 500 ms for a reply, because sampling runs on the main thread.
- `xpc_connection_set_peer_code_signing_requirement` returns an error for a requirement it cannot parse and then checks nothing at all, so both ends close the connection on any error from it (`ConnectionRef::require`). A caller that fails the requirement gets no reply: the Helper gets "Peer Forbidden" and cancels, and the caller sees "Connection interrupted" (`ClientError::Closed`).
- The Team ID comes from `CHIBECHI_TEAM_ID` at build time (`config::TEAM_ID`). Without it the Helper exits at start and the app never asks it, so every local `cargo` build runs in Limited Mode. Only `scripts/bundle-app.sh` builds a copy that can use the Helper.
- SMAppService registers a daemon only from inside a signed `.app` that holds `Contents/Library/LaunchDaemons/<label>.plist`; from `cargo run` the status is "not found". Never register or install the Helper on a development Mac from an agent session: the manual steps are in `docs/release-checklist.md`.
- The Helper exits when its last caller leaves, so an updated Helper takes effect at the next launch. Still bump `protocol::VERSION` when a message changes shape.
- libproc CPU times are Mach ticks, not nanoseconds: multiply by `mach_timebase_info` (125/3 on Apple Silicon).
- `proc_pidpath(0)` fails with ESRCH: `kernel_task` has no executable file, so it is named by its short name.
- Reading ~1,000 Processes costs about 10 ms per Sample, almost all of it kernel time inside libproc (measured with a C program too), so about 1% CPU at a 1-second rate. Paths and user names are cached per Process to keep it there. Sampling runs on the main thread.

## Build gotchas

- gpui comes from `zed-industries/gpui` and gpui-component from `longbridge/gpui-kit` (the renamed gpui-component repo; the crate is still `gpui-component`), each pinned to one `rev` in the root `Cargo.toml` (ADR 0003).
- gpui-component asks for gpui `=0.3.0` from crates.io. The root `[patch.crates-io]` points every gpui crate at our pinned git rev, so there is one copy. Bump all the revs together, then check `cargo tree -d | grep gpui` prints nothing.
- `gpui_platform` must keep the `runtime_shaders` feature. This Mac has Xcode Command Line Tools only, with no `metal` compiler, so gpui's offline shader build fails without it. The shaders compile when the app starts.
- CI (`.github/workflows/ci.yml`) pins Rust in `RUST_TOOLCHAIN`, so a new release's clippy lints never break CI unasked. Bump it on purpose.
- gpui-component's theme starts in Light. `main.rs` syncs it with the system appearance when the window opens and on every change.
- The Level bands in `metric_view` sit behind a `LineChart` and assume its plot fills the chart above the x-axis gap (`TEXT_SIZE + TEXT_GAP * 4`, the chart's private `AXIS_GAP`), with `y_padding(0., 0.)` and y labels `Inside`. After a gpui-component bump, check the bands still meet the y-axis ticks.
- A gpui click or menu handler runs inside its window's update, and a nested `window.update` on that window fails quietly ("window not found"). Open a dialog from such a handler with `window.open_alert_dialog` when you have the `Window`, else wrap the update in `cx.defer` (`helper_menu::show`).
- To confirm the app window opened, run `swift scripts/list-windows.swift chibechi` while the app runs (`ChiBeChi` for the bundled app, whose window owner is its bundle name). `screencapture` fails here: there is no Screen Recording permission.
- When the screen is locked or the display sleeps (common during long agent runs), gpui treats every window as hidden and draws nothing. CPU numbers taken then show the hidden cost only, not the cost with the window open.

## Testing

- Core tests drive the public API with `FakePlatform` replaying a Sample file (JSON Lines) from `crates/core/tests/fixtures/`. Record one on this Mac with `cargo run -p chibechi --example record_samples -- <file.jsonl> [count]`.
- Every Sample field after `timestamp` is `#[serde(default)]`, so a missing field reads as `Unavailable::NotRecorded`. Keep new fields defaulted so old fixtures stay valid. The same goes for new `Process` fields.
- Process tests build their Samples in code (`crates/core/tests/processes.rs`) instead of recording them: a recorded Process list holds the user's account name, Apps and home folder paths.
- `crates/app/tests/live.rs` runs the same API against `MacPlatform`.
- Tests never reach the internet. `crates/app/tests/latest_release.rs` points `latest_release::fetch` at a stub server on 127.0.0.1 and checks the exact request headers, so a new header fails it on purpose.
- To run the app without touching your own settings and version check file, start it with `HOME` set to an empty temp folder: `std::env::home_dir` reads `HOME`.
- Slow live tests are `#[ignore]` so local runs stay fast, and CI runs them with `-- --include-ignored`. `crates/app/tests/cpu_budget.rs` (one test per file, so `getrusage(RUSAGE_SELF)` measures only it) samples for 60 s and fails above 1% CPU. Run it with `cargo test -p chibechi --test cpu_budget -- --include-ignored`.
- `crates/helper/src/connection_tests.rs` runs the Helper and the `Client` over real XPC inside the test program, on an anonymous listener, so nothing is installed. It gets the test program's own designated requirement from `codesign`, to have one requirement that passes and one (another Team ID) that fails. Protocol and requirement rules are tested at the library's public API (`crates/helper/tests/`).
