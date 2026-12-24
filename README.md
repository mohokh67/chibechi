# ChiBeChi

A free and open-source activity monitor for Apple Silicon Macs, written in Rust. It aims to show everything the Mac is doing (CPU, GPU, memory, disk, network, Sensors and every Process) in one window, and to explain it in plain words.

ChiBeChi is at an early stage. Today the app opens a window with a sidebar, a CPU page, a Memory page and a Processes page. The CPU page shows total CPU load on a live chart that covers the last 60 seconds. Hover the metric's name or value for a one-sentence explanation, or click "?" for a longer one. The chart shows green, yellow and red Levels (Normal, Busy, At its limit) with a legend, in colors chosen to stay readable for color-blind users. The window follows the system dark or light appearance.

The Memory page shows memory pressure for the last 60 seconds as a strip of green, yellow and red cells (Normal, High, Very high), the same Level macOS itself reports and Activity Monitor shows. Below it are the memory categories Activity Monitor uses (physical memory, memory used, App memory, wired memory, compressed memory and cached files), written the same way ("32.00 GB"), then live charts of swap used and swap activity, and the 5 Processes that use the most memory. Each category has a hover tooltip and a "?" that explains it in plain words, for example what wired memory is.

The CPU page also shows each cluster on its own: performance cores apart from efficiency cores, with a bar for the load of each core and a chart of the cluster's clock speed. Then come the user/system split of the load, the load average over the last 1, 5 and 15 minutes as Terminal's `uptime` shows it, and CPU power in watts where the Mac reports it (an M6 with macOS 27.3 does not, so it reads "Unavailable"). None of this needs root. At the bottom, the CPU page lists the 5 Processes that use the most CPU. The Processes page lists every running Process with its CPU, memory, threads, user, PID and path. Click a column's sort arrow to sort by it, type in the search box to find a Process by name or PID, and hover a column header to learn what it means. macOS hides the CPU, memory and thread count of Protected Processes (those of other users, such as root) from normal apps. ChiBeChi shows those values as "Unavailable", with the reason on hover, never as 0.

The Processes page groups Processes by App by default: one row per App (such as "Google Chrome") with the totals of its Processes, which opens to show its helpers and XPC services. Click the arrow or double-click the row to open it. An App is the one macOS holds responsible for a Process, or else the `.app` bundle its program is in; a Process with neither has a row of its own. The Tree view shows each Process under the Process that started it, and the Flat view lists every Process on its own. The page keeps the chosen view while ChiBeChi runs. The search box also finds an App by name. A Process Action on an App goes to every Process of the App, except Quit, which asks the App to quit the same way Cmd-Q does.

Select a Process to Quit, Force Kill, Suspend or Resume it, or to send it any Unix signal from the Send Signal menu. ChiBeChi asks before every Force Kill, and blocks every Process Action on `kernel_task` and `launchd`, because stopping them would crash the Mac. A line above the table shows the result: done, refused (a Process that is still running after Quit) or failed with the reason. Suspended Processes are tagged in the table. Without the Helper, macOS lets ChiBeChi act only on your own Processes.

ChiBeChi takes a Sample and redraws at the update rate: every second by default. To change it, open Settings (Cmd-,) and pick 0.5, 1, 2 or 5 seconds. ChiBeChi remembers the choice. While its window is hidden (minimized, covered or behind a locked screen), ChiBeChi stops drawing but keeps taking Samples.

ChiBeChi saves its Samples as History in `~/Library/Application Support/ChiBeChi/history.sqlite` while it runs: every Sample for 24 hours, then 1-minute averages for 30 days, plus the top 20 Processes for CPU and for memory in each minute. History stays under about 500 MB, deleting the oldest minutes first. It never saves Ports, Connections or remote addresses, and a value macOS did not give stays marked as unavailable, never 0. Closing the window keeps ChiBeChi running and recording; click its Dock icon or choose Window > ChiBeChi to bring the window back, and press Cmd-Q to stop it. If you use a tool that quits apps when their last window closes, add ChiBeChi to its exceptions. Turn on "Open at login (hidden)" in Settings to start recording, with no window, when you log in. Pages don't show past History yet: the time range picker comes next.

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
