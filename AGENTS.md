# ChiBeChi

## Agent skills

### Issue tracker

Issues and specs live in GitHub Issues on `mohokh67/chibechi`, managed with the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

Default five-role vocabulary: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.

## Code layout

- `crates/core` (`chibechi-core`): Sample, the Platform trait, `FakePlatform`, `Monitor` (takes Samples, answers chart queries for a `TimeRange`) and `Metric` (`src/metric.rs`). No UI, no macOS calls.
- `crates/app` (`chibechi`): the gpui UI (`main.rs`) and `MacPlatform`, the real Platform (`src/platform.rs`). `MacPlatform` sits in the library so tests and examples can use it.
- Every macOS call goes in `MacPlatform`. The core only sees what the Platform returns.
- An unavailable value is `Value::Unavailable(reason)`, never 0. Charts get `f64::NAN` for it, which the gpui-component `LineChart` skips.
- Each metric is one `Metric` const in `crates/core/src/metric.rs`: name, one-sentence `summary` (hover tooltip), longer `explanation` (the "?" popover), `Unit` and `Levels`. Write values with `Metric::format`, never by hand. Pages show a metric with `metric_view::live_chart` (app); a new metric needs no new UI code. New units go in `Unit`, matching how Activity Monitor or Finder writes them.
- `Levels` with `red_from` below `yellow_from` means a lower value is worse (battery charge, health, charger power, time left). Each Level covers its start value up to the next start, not included. Use `Levels::bands()` instead of comparing boundaries by hand.
- Sensors live in `crates/core/src/sensor.rs`: the `Sensors` and `Battery` Sample sections, the `Sensor` and `BatteryDetail` enums (each has `metric()`), their Metric consts (kept out of `metric.rs`), and the Monitor queries `sensor`, `fan_count` and `battery`. `Sample.battery` is `Value<Battery>`, `NoBattery` on a Mac without one.
- Slow-changing values (battery details) use `metric_view::value_card` instead of a chart.
- Level colors come only from `palette::level_color` (app). Its test simulates protanopia, deuteranopia and tritanopia on the light and dark backgrounds, so keep it passing when you change a color.

## Sensor gotchas

- Sensors read without root. `platform/smc.rs` sends only the SMC read commands, never a write, so ChiBeChi never changes a fan or other hardware setting. Keep it that way.
- Apple does not document SMC keys. `platform/sensors.rs` uses the families macmon and Stats use: `Tp` performance cores, `Te` efficiency cores, `Tg` GPU, `TH0` SSD, `F<n>Ac` fans, `PSTR` whole Mac. This matches M4 and later; M1 and M2 put both CPU clusters under `Tp`, and M3 uses `Tf`, so some cards can read "this Mac does not report it" there.
- Each SMC value read is a round trip to the SMC firmware, about 100 µs. A Sample reads about 60 keys, about 7 ms on the main thread (CPU time is small).
- IOReport's "Energy Model" group on this Mac mini (M6, macOS 27.3) gives only GPU energy to normal apps, so CPU and memory power read `NotReported` here. Older Macs also give `CPU Energy` and `DRAM` channels, which the same code adds up.
- A Mac mini has an `AppleSmartBattery` IORegistry entry with `BatteryInstalled = No` and zeros. Decide "has a battery" from the power-source list (`IOPSCopyPowerSourcesList`), never from that entry. This Mac has no battery, so battery reading is only tested with fake Samples.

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
- Every Sample field after `timestamp` is `#[serde(default)]`, so a missing field reads as `Unavailable::NotRecorded`. Keep new fields defaulted so old fixtures stay valid.
- `crates/app/tests/live.rs` runs the same API against `MacPlatform`. CI runners are virtual Macs with no Sensors and no battery, so live tests accept "unavailable with a reason" as well as a value.
- `crates/core/tests/fixtures/sensors.jsonl` is a Mac mini (one fan, no battery). Battery tests build fake Samples from `{"timestamp":...}` lines and set `sample.battery`, so they keep compiling when Sample gains fields.
