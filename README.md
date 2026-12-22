# ChiBeChi

A free and open-source activity monitor for Apple Silicon Macs, written in Rust. It aims to show everything the Mac is doing (CPU, GPU, memory, disk, network, Sensors and every Process) in one window, and to explain it in plain words.

ChiBeChi is at an early stage. Today the app opens a window with a sidebar, a CPU page and a Sensors page. The CPU page shows total CPU load on a live chart that updates every second and covers the last 60 seconds. Hover the metric's name or value for a one-sentence explanation, or click "?" for a longer one. The chart shows green, yellow and red Levels (Normal, Busy, At its limit) with a legend, in colors chosen to stay readable for color-blind users. The Sensors page shows the temperature of the chip, its CPU cores, its GPU and the SSD, each fan's speed, and the power the CPU, GPU, memory and whole Mac use, on the same kind of live chart. On a Mac laptop it also shows the battery's charge, health, cycle count, charger power, time left and temperature. ChiBeChi reads all of this without admin rights and never changes a hardware setting. A value this Mac does not report is marked as unavailable, with the reason, never shown as 0. The window follows the system dark or light appearance.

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
