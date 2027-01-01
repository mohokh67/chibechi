# ChiBeChi

## Agent skills

### Issue tracker

Issues and specs live in GitHub Issues on `mohokh67/chibechi`, managed with the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

Default five-role vocabulary: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.

## Crates

- `crates/core` (`chibechi-core`): Sample, the Platform trait, `FakePlatform`, `Monitor` (takes Samples, records them to History when made with `Monitor::with_history`, answers chart queries for a `TimeRange` and gives the newest Sample's Processes), `History` (`src/history.rs`), `Metric` (`src/metric.rs`) and the Process queries (`src/process.rs`: `process_rows` for the table, `top_processes` for the top lists, `ProcessColumn` for headers, cell text and sorting). No UI, no macOS calls.
- `crates/app` (`chibechi`): the gpui UI (`main.rs`) and `MacPlatform`, the real Platform (`src/platform.rs`). `MacPlatform` sits in the library so tests and examples can use it.

## Rules for every change

- Every macOS call goes in `MacPlatform` (with the libproc reads it shares with the Helper in `chibechi-helper`). The core only sees what the Platform returns.
- An unavailable value is `Value::Unavailable(reason)`, never 0. Charts get `f64::NAN` for it, which the gpui-component `LineChart` skips.
- A Process is the same Process only with the same PID and PID version (`Process::is_same_process`). Never match, select or act on a Process by PID alone: PIDs are reused, and the PID version also changes when a Process runs another program.
- The spec's budget is under 1% CPU at 1 s with the window open; `tests/cpu_budget.rs` checks it in a release build, which users run. CI runs it in its own step (`--release`), and its debug Tests step skips it by name. Each compromise made to get under 1% is listed in #67. On the dev Mac (M6, about 1,040 Processes, nothing else running) it reads 0.72 to 0.91% in release, a mean of 0.83% over 3 runs, where main before that change read 0.95% (2026-12-27). Single runs swing by about 0.1 points either way, and a busy Mac often reads lower, not higher, so one reading proves nothing. Never raise the limit, slow the rate or narrow what the test does. The test draws nothing: with its window on Overview the real app reads about 1.2% (main thread 0.49%, other threads 0.70%, 2026-12-29), which the owner accepted in place of the spec's 1%. So compare a change to drawing with main by `scripts/window-cpu.py`; no test catches it.
- Every compromise (a rule relaxed, a value left out, a check weakened, a decision taken for the user) goes in the PR body and in a GitHub issue, so it is checked later.
- A merge into main that raises the version in `Cargo.toml` publishes a release at once. A PR with a change that users can see raises it, and a PR that changes the Helper says so in its body, because the owner checks that by hand before the merge. `docs/agents/release.md` has both rules.
- Location permission is requested only through `Monitor::show_network_name(true)`, which runs on the user's click on the network-name section. Never call it (or `SampleReader::request_location_permission`) from a test, live test, example or app run: it shows a macOS dialog. Core tests check the flow with `FakePlatform::location_requests()`.
- SMAppService registers a daemon only from inside a signed `.app` that holds `Contents/Library/LaunchDaemons/<label>.plist`; from `cargo run` the status is "not found". Never register or install the Helper on a development Mac from an agent session: the manual steps are in `docs/release-checklist.md`.
- Never run `notarize.sh` or `update-tap.sh` for real from an agent session: they send code to Apple and commit to the tap. Test them with a fake `xcrun` or `gh` first on `PATH`. Ad hoc builds (`CHIBECHI_SIGN_IDENTITY=-`) go through `bundle-app.sh` and `make-dmg.sh`, and Gatekeeper (`spctl`) rejects them.
- To run the app without touching your own settings, version check file, History and LaunchAgents, start it with `HOME` set to an empty temp folder: `std::env::home_dir` reads `HOME`. Inspect its History with `sqlite3 "file:<path>?mode=ro"`.

## Checks before a merge

- main takes changes only through a PR whose `ci` check is green. The ruleset "Protect main" (`scripts/setup-release.sh` sets it up) has no exception, not for the owner either.
- CI runs for each PR, also for a draft, and again after each push. A merge into main does not start it. `ci` (Linux) checks the format, the shell scripts and the core. `ci-mac` checks the app and the Helper too, but is not required, because GitHub's macOS arm64 runners are often short of capacity (a job is cancelled after 15 minutes with "not acquired by Runner of type hosted"). A run by hand (`gh workflow run CI --repo mohokh67/chibechi --ref <branch>`) does not count for the required check. Keep a PR a draft until it is finished.
- `scripts/ci-local.sh [checkout]` runs CI's checks on this Mac: every one-line `run: cargo ...` step of the checkout's `ci.yml`, in order, with its `RUST_TOOLCHAIN`. It prints one line per step and the end of a failing step's log (full logs in `<checkout>/target/ci-local/`), so read its output, not the logs, unless a step fails. Before merging a PR, run it on the PR's final head (main merged in, everything committed); `ci` does not check the app or the Helper, so merge only after a green run there. You do not have to wait for `ci-mac`. The CPU budget test in it measures this Mac, so other builds at the same time can make it read high.

## Area files

Before you plan or change code, read each file in `docs/agents/` whose task or path below fits; most changes fit two or more. Add a new note to the file of its area, not here: this file stays under 10 KB.

- `cpu-budget.md`: the sampling loop, how to measure, what each part costs. Before you change anything that runs on every Sample or every draw (`sampler.rs`, `sampling.rs`, `Monitor::take_sample`, a reader in `platform/`), change when a read runs (the update rate, a `Monitor::watch_...` switch), or measure CPU cost.
- `ui.md`: look, colors, keyboard, kept parts (`Still`), gpui traps, how to see the app. Before you add a page, or change what a window draws, what a key or click does, or a System Settings link.
- `metrics.md`: `Metric`, `Unit`, Levels, charts, top lists. Before you add a shown value or a page, or change `metric.rs`, `metric_view.rs` or `top_list.rs`.
- `cpu-gpu-memory-disk.md`: where these values come from. Before you change `cpu.rs`, `gpu.rs`, `memory.rs`, `disk.rs` or IOReport reads.
- `sensors.md`: SMC, power, battery. Before you change `sensor.rs`, `sensors.rs`, `smc.rs` or `battery.rs`.
- `network.md`: speeds, totals, network use of each Process, Wi-Fi. Before you change `network.rs`, `wifi.rs`, `platform/network/`, `protected_traffic.rs` or `root_probe.rs`.
- `processes.md`: the Process reader, idle reads, PID version, labels, Apps. Before you show or average a per-Process value, or change `process*.rs`, `labels.rs` or `app.rs`.
- `process-actions.md`: rules, signals, App Quit. Before you change `action.rs`, `actions.rs` or `process_actions.rs`.
- `process-detail.md`: before you change `process_detail*.rs`, `detail.rs` or anything that holds environment variables.
- `ports.md`: sockets, owners, launchd services, host names. Before you change `ports*.rs`, `sockets.rs`, `launchd.rs` or `host_names.rs`.
- `helper.md`: requests, who may ask, XPC, Limited Mode. Before you change `crates/helper`, `data_mode.rs`, `limited_mode.rs` or what shows for a value that needs the Helper.
- `history.md`: the SQLite file, averages, past ranges. Before you change what is saved, `history.rs`, `time_range.rs` or a page's past range.
- `diagnosis-overview.md`: before you change `diagnosis*.rs`, `overview*.rs` or `thermal.rs`.
- `app-lifecycle.md`: before you add a setting, a saved file or a network request, or change launch, onboarding, quit, open at login, record mode or the version check.
- `build.md`: before you change a dependency, a gpui `rev`, a build profile, `Cargo.toml`, `ci.yml` or `audit.yml`.
- `release.md`: before you raise the version, or change the Helper, `release.yml`, `bundle/` or a signing, dmg or cask script (`docs/release.md` is the maintainer's guide).
- `testing.md`: before you write a test or record a fixture.
