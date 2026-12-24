# ChiBeChi

A free and open-source activity monitor for Apple Silicon Macs, written in Rust. It aims to show everything the Mac is doing (CPU, GPU, memory, disk, network, Sensors and every Process) in one window, and to explain it in plain words.

ChiBeChi is at an early stage. Today the app opens a window with a sidebar, a CPU page and a Processes page. The CPU page shows total CPU load on a live chart that covers the last 60 seconds. Hover the metric's name or value for a one-sentence explanation, or click "?" for a longer one. The chart shows green, yellow and red Levels (Normal, Busy, At its limit) with a legend, in colors chosen to stay readable for color-blind users. The window follows the system dark or light appearance.

Below the chart, the CPU page lists the 5 Processes that use the most CPU. The Processes page lists every running Process with its CPU, memory, threads, user, PID and path. Click a column's sort arrow to sort by it, type in the search box to find a Process by name or PID, and hover a column header to learn what it means. macOS hides the CPU, memory and thread count of Protected Processes (those of other users, such as root) from normal apps. ChiBeChi shows those values as "Unavailable", with the reason on hover, never as 0.

ChiBeChi takes a Sample and redraws at the update rate: every second by default. To change it, open Settings (Cmd-,) and pick 0.5, 1, 2 or 5 seconds. ChiBeChi remembers the choice. While its window is hidden (minimized, covered or behind a locked screen), ChiBeChi stops drawing but keeps taking Samples.

ChiBeChi saves its Samples as History in `~/Library/Application Support/ChiBeChi/history.sqlite` while it runs: every Sample for 24 hours, then 1-minute averages for 30 days, plus the top 20 Processes for CPU and for memory in each minute. History stays under about 500 MB, deleting the oldest minutes first. It never saves Ports, Connections or remote addresses, and a value macOS did not give stays marked as unavailable, never 0. Closing the window keeps ChiBeChi running and recording; click its Dock icon or choose Window > ChiBeChi to bring the window back, and press Cmd-Q to stop it. If you use a tool that quits apps when their last window closes, add ChiBeChi to its exceptions. Turn on "Open at login (hidden)" in Settings to start recording, with no window, when you log in.

The toolbar above every page picks the time range: Live, 1 hour, 24 hours or 30 days. Live shows the last 60 seconds. The other ranges show History, as 360 averages that each cover 10 seconds, 4 minutes or 2 hours. A gap in the line means ChiBeChi was not running then, or the Mac was asleep. To answer "what used the CPU at 3 a.m.?", pick 24 hours and click the chart at 3 a.m.: a mark shows the moment, and the top 5 list and the Processes page show the Processes that used the most CPU and memory in that minute. A page with live data only says "Live only" in the toolbar. A past range reads History once a minute, so it costs less than Live.

Once a day, ChiBeChi asks GitHub Releases if a newer version exists. When one does, the main window shows a notice with a link to its release page. ChiBeChi never downloads or installs anything, and the request carries no data about you or your Mac. This check is ChiBeChi's only network request. To turn it off, open Settings and switch off "Check for a new version once a day". ChiBeChi sends no telemetry, analytics or crash reports.

## Requirements

- An Apple Silicon Mac with macOS 14 or later.
- Rust (CI uses the version in `.github/workflows/ci.yml`).
- Xcode Command Line Tools. Full Xcode is not needed.

## Build and run

```sh
cargo run -p chibechi
```

The first build takes several minutes, because it compiles gpui.

## Tests

```sh
cargo test --workspace
```

Most tests replay Samples recorded on a real Mac, so they need no special hardware. The tests in `crates/app/tests/` read the Mac they run on.

Slow tests are skipped by default. CI runs them all, and so does this command. It takes over a minute, because it measures ChiBeChi's own CPU use at the 1-second update rate for 60 seconds and fails above 1%:

```sh
cargo test --workspace -- --include-ignored
```

To record new Samples from your Mac into a test file (one Sample per second):

```sh
cargo run -p chibechi --example record_samples -- samples.jsonl 70
```

## License

ChiBeChi is licensed under the GNU General Public License, version 3 or (at your option) any later version. See [LICENSE](LICENSE).
