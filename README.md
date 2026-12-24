# ChiBeChi

A free and open-source activity monitor for Apple Silicon Macs, written in Rust. It aims to show everything the Mac is doing (CPU, GPU, memory, disk, network, Sensors and every Process) in one window, and to explain it in plain words.

ChiBeChi is at an early stage. Today the app opens a window with a sidebar, a CPU page, a Network page and a Processes page. The CPU page shows total CPU load on a live chart that updates every second and covers the last 60 seconds. Hover the metric's name or value for a one-sentence explanation, or click "?" for a longer one. The chart shows green, yellow and red Levels (Normal, Busy, At its limit) with a legend, in colors chosen to stay readable for color-blind users. The window follows the system dark or light appearance.

Below the chart, the CPU page lists the 5 Processes that use the most CPU. The Processes page lists every running Process with its CPU, memory, threads, user, PID and path. Click a column's sort arrow to sort by it, type in the search box to find a Process by name or PID, and hover a column header to learn what it means. macOS hides the CPU, memory and thread count of Protected Processes (those of other users, such as root) from normal apps. ChiBeChi shows those values as "Unavailable", with the reason on hover, never as 0.

The Network page shows download and upload speed on live charts, how much the Mac downloaded and uploaded since ChiBeChi started, each connected Network Interface (such as Wi-Fi or a VPN) with its speed and totals, and the 5 Processes that download and upload the most. A VPN's data also crosses the Wi-Fi or Ethernet it runs over, so the Mac's speed and totals count it once. The Processes page has Download and Upload columns too. macOS gives normal apps the network use of the user's own Processes only, so for Protected Processes these show "Unavailable" (see `docs/adr/0005-per-process-network-own-processes-only.md`).

When the Mac uses Wi-Fi, the Network page also shows a Wi-Fi section: signal strength and noise with green, yellow and red Levels, link speed, channel and IP addresses. ChiBeChi reads these only while the Network page is open, about every 3 seconds, and never saves them. macOS gives the network name only to Apps that may use Location, so ChiBeChi asks for Location permission only when you click "Show network name". If you said no, or Location Services is off, the section explains why the name is missing and opens the right System Settings pane. The section is hidden when Wi-Fi is off or not connected.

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
