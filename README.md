# ChiBeChi

A free and open-source activity monitor for Apple Silicon Macs, written in Rust. It aims to show everything the Mac is doing (CPU, GPU, memory, disk, network, Sensors and every Process) in one window, and to explain it in plain words.

ChiBeChi is at an early stage. Today the app opens a window with a sidebar, a CPU page, a Ports page and a Processes page. The CPU page shows total CPU load on a live chart that updates every second and covers the last 60 seconds. Hover the metric's name or value for a one-sentence explanation, or click "?" for a longer one. The chart shows green, yellow and red Levels (Normal, Busy, At its limit) with a legend, in colors chosen to stay readable for color-blind users. The window follows the system dark or light appearance.

Below the chart, the CPU page lists the 5 Processes that use the most CPU. The Processes page lists every running Process with its CPU, memory, threads, user, PID and path. Click a column's sort arrow to sort by it, type in the search box to find a Process by name or PID, and hover a column header to learn what it means. macOS hides the CPU, memory and thread count of Protected Processes (those of other users, such as root) from normal apps. ChiBeChi shows those values as "Unavailable", with the reason on hover, never as 0.

The Processes page groups Processes by App by default: one row per App (such as "Google Chrome") with the totals of its Processes, which opens to show its helpers and XPC services. Click the arrow or double-click the row to open it. An App is the one macOS holds responsible for a Process, or else the `.app` bundle its program is in; a Process with neither has a row of its own. The Tree view shows each Process under the Process that started it, and the Flat view lists every Process on its own. The page keeps the chosen view while ChiBeChi runs. The search box also finds an App by name. A Process Action on an App goes to every Process of the App, except Quit, which asks the App to quit the same way Cmd-Q does.

Select a Process to Quit, Force Kill, Suspend or Resume it, or to send it any Unix signal from the Send Signal menu. ChiBeChi asks before every Force Kill, and blocks every Process Action on `kernel_task` and `launchd`, because stopping them would crash the Mac. A line above the table shows the result: done, refused (a Process that is still running after Quit) or failed with the reason. Suspended Processes are tagged in the table. Without the Helper, macOS lets ChiBeChi act only on your own Processes.

The Ports page lists every Listening Port (a port where a Process waits for others to connect) and every Connection over TCP and UDP, IPv4 and IPv6, with the App and Process that own it. Each Listening Port shows its Exposure: "This Mac only" when it listens on a loopback address, or "Open to network", highlighted, when other devices can reach it. Connections show the remote address as numbers, their state, bytes in and out and how long ago they opened. Type a port number in the search box to see its owner at once, and select a row to Quit or Force Kill the owner with the usual confirmation. Ports data is live only: ChiBeChi never saves it. Without the Helper, macOS shows ChiBeChi only the ports of your own Processes.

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

Most tests replay Samples recorded on a real Mac, so they need no special hardware. The tests in `crates/app/tests/live.rs` read the Mac they run on.

To record new Samples from your Mac into a test file (one Sample per second):

```sh
cargo run -p chibechi --example record_samples -- samples.jsonl 70
```

## License

ChiBeChi is licensed under the GNU General Public License, version 3 or (at your option) any later version. See [LICENSE](LICENSE).
