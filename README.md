# ChiBeChi

A free and open-source activity monitor for Apple Silicon Macs, written in Rust. It aims to show everything the Mac is doing (CPU, GPU, memory, disk, network, Sensors and every Process) in one window, and to explain it in plain words.

ChiBeChi is at an early stage. Today the app opens a window with a sidebar, a CPU page, a Memory page and a Processes page. The CPU page shows total CPU load on a live chart that updates every second and covers the last 60 seconds. Hover the metric's name or value for a one-sentence explanation, or click "?" for a longer one. The chart shows green, yellow and red Levels (Normal, Busy, At its limit) with a legend, in colors chosen to stay readable for color-blind users. The window follows the system dark or light appearance.

The Memory page shows memory pressure for the last 60 seconds as a strip of green, yellow and red cells (Normal, High, Very high), the same Level macOS itself reports and Activity Monitor shows. Below it are the memory categories Activity Monitor uses (physical memory, memory used, App memory, wired memory, compressed memory and cached files), written the same way ("32.00 GB"), then live charts of swap used and swap activity, and the 5 Processes that use the most memory. Each category has a hover tooltip and a "?" that explains it in plain words, for example what wired memory is.

Below the chart, the CPU page lists the 5 Processes that use the most CPU. The Processes page lists every running Process with its CPU, memory, threads, user, PID and path. Click a column's sort arrow to sort by it, type in the search box to find a Process by name or PID, and hover a column header to learn what it means. macOS hides the CPU, memory and thread count of Protected Processes (those of other users, such as root) from normal apps. ChiBeChi shows those values as "Unavailable", with the reason on hover, never as 0.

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
