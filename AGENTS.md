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
- Tooltips use `metric_view::plain_words_tooltip`. A table cell shows an unavailable value as "Unavailable" with `Unavailable::text()` ("Unavailable: needs the Helper") on hover, because the full text does not fit a narrow column.
- A page of related metrics follows the Network page: an enum per group (`NetworkSpeed`, `NetworkTotal`) with `ALL` and `metric()`, and a `Monitor` query per group built on `Monitor::series` (`crates/core/src/network.rs`). A value without a chart uses `metric_view::value_card`.
- Network totals since ChiBeChi started come from interface byte counters, kept in `NetworkTotals` inside the `Monitor` because they reach past the Live range. The Mac's speed and totals leave VPN interfaces out, because their data also crosses the Wi-Fi or Ethernet interface that carries them.
- Levels go the other way (a lower value is worse, as for Wi-Fi signal strength) when `red_from` is below `yellow_from`. `Levels::bands()` gives each Level's start; the legend lists green first either way.
- Wi-Fi details (`crates/core/src/wifi.rs`) are live only: `Network.wifi` is `#[serde(skip)]`, because its IP addresses and network name are personal data. Never put them in a Sample file, a fixture or History. The UI reads them only while the Network page is open (`Monitor::watch_wifi`, called from the sidebar click in `main_window.rs`).
- A value written as text (the Wi-Fi channel, IP addresses, network name) is a `Field` const (name, summary, explanation) shown with `metric_view::explained_name`, which gives the same tooltip and "?" popover as a `Metric`.
- System Settings links come only from `SettingsPane` (`crates/core/src/system_settings.rs`), a fixed list of `x-apple.systempreferences:` addresses, opened with `cx.open_url(pane.url())`. Never build such an address from data.
- Location permission is requested only through `Monitor::show_network_name(true)`, which runs on the user's click on the network-name section. Never call it (or `Platform::request_location_permission`) from a test, live test, example or app run: it shows a macOS dialog. Core tests check the flow with `FakePlatform::location_requests()`.
- Level colors come only from `palette::level_color` (app). Its test simulates protanopia, deuteranopia and tritanopia on the light and dark backgrounds, so keep it passing when you change a color.

## macOS gotchas

- Per-Process data comes from libproc in `crates/app/src/platform/processes.rs`. Without root, `proc_listallpids`, `PROC_PIDT_SHORTBSDINFO` (name, user, parent) and `proc_pidpath` work for every Process; `proc_pid_rusage`, `PROC_PIDTASKINFO` and `PROC_PIDTBSDINFO` fail with EPERM for other users' Processes. EPERM becomes `Unavailable::NeedsHelper`.
- libproc CPU times are Mach ticks, not nanoseconds: multiply by `mach_timebase_info` (125/3 on Apple Silicon).
- `proc_pidpath(0)` fails with ESRCH: `kernel_task` has no executable file, so it is named by its short name.
- Per-Process network use comes from Apple's private NetworkStatistics framework (`crates/app/src/platform/network/statistics.rs`, loaded with `dlopen`), which calls back on its own dispatch queue. macOS 27.3 shows it only the user's own sockets: other users' need Apple's private `com.apple.private.network.statistics` entitlement, and so do the `pcblist_n` sysctls (ADR 0005). `nettop -L` sees all but costs about 125% CPU.
- A socket's report carries its PID only after `NStatSourceQueryDescription`, and its description can be out of date (read before the socket connected). So Process bytes are the Wi-Fi + wired + cellular counters, which leave loopback out; `rxBytes`/`txBytes` include loopback. A VPN socket counts as the interface that carries it.
- Interface byte counters come from the `NET_RT_IFLIST2` sysctl (64-bit; `getifaddrs` gives 32-bit ones that wrap at 4 GB) and names from SystemConfiguration. "Connected" means up, not loopback, with IPv4 or non-link-local IPv6, which leaves out idle `utun`, `awdl0` and `llw0` interfaces.
- Wi-Fi details come from CoreWLAN and Location permission from CoreLocation (`crates/app/src/platform/network/wifi.rs`), called with objc2 `msg_send!`. Both frameworks are linked with empty `#[link]` blocks, so `class!` finds their classes (check with `otool -L`). One reading takes about 6 ms, nearly all of it waiting for macOS's Wi-Fi service (0.3 ms CPU), so it runs only while watched and at most every 3 s.
- CoreWLAN gives 0 for signal, noise and link speed when it has no reading (shown as unavailable), and no channel while Wi-Fi is not in a network (the section is hidden). It gives the SSID only with Location permission. Reading `authorizationStatus` and `locationServicesEnabled` shows no dialog. On this Mac Location Services is off, so the status reads `ServicesOff`.
- The app bundle needs `NSLocationUsageDescription` in its Info.plist, and with the Hardened Runtime the `com.apple.security.personal-information.location` entitlement, or macOS never shows the Location dialog. An unbundled `cargo run` binary may get no dialog at all.
- `host_statistics` CPU ticks can stay the same between two Samples close together, more often when one test Process takes many Samples, so the live total CPU test takes Samples until one measures (up to 3 s).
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
- `crates/core/tests/fixtures/network.jsonl` was recorded while `curl` downloaded at 400 KB/s, then stripped with `python3 -I scripts/strip-network-samples.py <raw> <fixture> curl` (keeps launchd and curl, account name becomes "alice").
- Process tests build their Samples in code (`crates/core/tests/processes.rs`) instead of recording them: a recorded Process list holds the user's account name, Apps and home folder paths.
- Wi-Fi tests (`crates/core/tests/wifi.rs`) build their Samples in code, with documentation addresses (192.0.2.0/24, 2001:db8::/32). The live Wi-Fi test never prints the Wi-Fi details it reads.
- `crates/app/tests/live.rs` runs the same API against `MacPlatform`.
