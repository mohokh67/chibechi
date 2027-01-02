# ChiBeChi

A free and open-source activity monitor for Apple Silicon Macs, written in Rust. It aims to show everything the Mac is doing (CPU, GPU, memory, disk, network, Sensors and every Process) in one window, and to explain it in plain words.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/03-cpu-dark.png">
  <img alt="The CPU page of ChiBeChi, with charts of the total CPU load, each performance core and the clock speed" src="docs/screenshots/03-cpu-light.png">
</picture>

ChiBeChi is at an early stage. Today the app opens a window with a sidebar, an Overview page, a Diagnosis page, a CPU page, a Memory page, a GPU page, a Disk page, a Network page, a Ports page, a Sensors page and a Processes page. The CPU page shows total CPU load on a live chart that covers the last 60 seconds. Hover the metric's name or value for a one-sentence explanation, or click "?" for a longer one. The chart shows green, yellow and red Levels (Normal, Busy, At its limit) with a legend, in colors chosen to stay readable for color-blind users. You can pick other colors, and let them fill the chart, in Settings. The window follows the system dark or light appearance, with a look of its own for each, unless you pick one in Settings.

The Memory page shows memory pressure for the last 60 seconds as a strip of green, yellow and red cells (Normal, High, Very high), the same Level macOS itself reports and Activity Monitor shows. Below it are the memory categories Activity Monitor uses (physical memory, memory used, App memory, wired memory, compressed memory and cached files), written the same way ("32.00 GB"), then live charts of swap used and swap activity, and the 5 Processes that use the most memory. Each category has a hover tooltip and a "?" that explains it in plain words, for example what wired memory is.

The CPU page also shows each cluster on its own: performance cores apart from efficiency cores, with a bar for the load of each core and a chart of the cluster's clock speed. Then come the user/system split of the load, the load average over the last 1, 5 and 15 minutes as Terminal's `uptime` shows it, and CPU power in watts where the Mac reports it (an M6 with macOS 27.3 does not, so it reads "Unavailable"). None of this needs root. At the bottom, the CPU page lists the 5 Processes that use the most CPU. The Processes page lists every running Process with its CPU, memory, disk read and write speed, threads, user, PID and path. Click a column's sort arrow to sort by it, type in the search box to find a Process by name or PID, and hover a column header to learn what it means. macOS hides the CPU, memory, disk use and thread count of Protected Processes (those of other users, such as root) from normal apps. Without the Helper, ChiBeChi runs in Limited Mode and shows those values as "Unavailable", with the reason on hover, never as 0. To save CPU time, ChiBeChi reads a Process that has used no CPU for 1 second only once every 5 seconds. Its CPU, memory, disk and thread values then show in grey, with a note on hover that they can be up to 5 seconds old. Its PID version is still checked every second, so a Process Action always reaches the right Process.

## Install

With Homebrew:

```sh
brew install --cask mohokh67/chibechi/chibechi
```

Homebrew can ask if you trust this cask, because it comes from ChiBeChi's own tap and not from Homebrew's list. Answer `y` to install it.

Without Homebrew, download `ChiBeChi-<version>.dmg` from the [latest release](https://github.com/mohokh67/chibechi/releases/latest), open it and drag ChiBeChi to Applications.

ChiBeChi is signed with a Developer ID and notarized by Apple, so macOS opens it without a security warning. At most, macOS asks once whether to open an app downloaded from the internet.

Maintainers: `docs/release.md` says how to cut a release.

## The Helper

The Helper is an optional part of ChiBeChi that reads the hidden data of Protected Processes as root, and runs Process Actions on them. It is a launch daemon inside ChiBeChi.app. On the first launch, a welcome screen explains Limited Mode and full data and offers Install Helper or Not now. Later, click Install Helper in the ChiBeChi menu, the Install Helper link at the bottom of the sidebar, or any value marked "needs the Helper" (hover an "Unavailable" value to see why it is missing). Then allow ChiBeChi under Allow in the Background in System Settings (macOS asks for an admin password). ChiBeChi then shows CPU, memory, disk use and threads for every Process, and network use too if your account is an admin account. Click Uninstall Helper to remove it, and ChiBeChi goes back to Limited Mode.

The bottom of the sidebar always says whether ChiBeChi has full data or runs in Limited Mode. It follows what the Helper actually gives: after an install it switches to full data within about 10 seconds, and after an uninstall it goes back to Limited Mode at the next Sample.

The Helper does two jobs only: it reads Process data (usage, Process Detail, the socket list and network use), and it runs the five Process Actions (Quit, Force Kill, Suspend, Resume and Send Signal). It runs a Process Action only when the user of ChiBeChi is an admin, never on `kernel_task` or `launchd`, and only on exactly the Process the user picked. It answers only a copy of ChiBeChi signed with ChiBeChi's Team ID and bundle identifier, and the app talks only to a Helper signed the same way. It has no UI, no network access and writes no files, and it runs only while ChiBeChi runs.

A copy built with plain `cargo` has no Team ID, so it never uses the Helper. To build a signed ChiBeChi.app with the Helper inside, use your own Apple Developer Team ID and signing identity:

```sh
CHIBECHI_TEAM_ID=ABCDE12345 \
CHIBECHI_SIGN_IDENTITY="Developer ID Application: Your Name (ABCDE12345)" \
scripts/bundle-app.sh
```

See `docs/release-checklist.md` for the checks to do before a release.

The Processes page groups Processes by App by default: one row per App (such as "Google Chrome") with the totals of its Processes, which opens to show its helpers and XPC services. Click the arrow or double-click the App's row to open it. An App is the one macOS holds responsible for a Process, or else the `.app` bundle its program is in; a Process with neither has a row of its own. The Tree view shows each Process under the Process that started it, and the Flat view lists every Process on its own. The page keeps the chosen view while ChiBeChi runs. The search box also finds an App by name. A Process Action on an App goes to every Process of the App, except Quit, which asks the App to quit the same way Cmd-Q does.

"Show all" under a list of top Processes, on the Overview or on the CPU, Memory, GPU, Disk or Network page, opens the Processes page sorted by the value of that list, largest first. It clears the search box and keeps the view and "Hide System Processes" as you left them. In the By App view each row is the total of an App, so the first row can differ from the first Process of the list. From a list of a past moment, the Processes page shows the same moment. A list of what happens now opens the Processes of now, so from the Memory, GPU, Disk or Network page the toolbar goes back to Live if you picked a past range on another page.

The icon of an App stands before its name and before the names of its Processes, on every page. A Process of no App, such as most background Processes, has a blank there. ChiBeChi reads each icon once, so an App that gets a new icon shows it after ChiBeChi starts again.

Two columns label each Process. "System Process" says Yes when its program ships with macOS: it lives on the read-only system volume or in a macOS cryptex (like Safari). "Protected Process" says Yes when another user, such as root, runs it. The two are independent: AirPlay Receiver is a System Process run by you, while a VPN's network extension is Protected but not a System Process. Switch on "Hide System Processes" at the top of the Processes page to focus on your own Apps. It is off by default, and ChiBeChi remembers it.

Select a Process to Quit, Force Kill, Suspend or Resume it, or to send it any Unix signal from the Send Signal menu. ChiBeChi asks before every Force Kill, and blocks every Process Action on `kernel_task` and `launchd`, because stopping them would crash the Mac. A line above the table shows the result: done, refused (a Process that is still running after Quit) or failed with the reason. Suspended Processes are tagged in the table. A Process Action on a Protected Process goes through the Helper, with no password prompt, after a confirmation that says which user the Process runs as (for an App, it names each Protected Process the action reaches). Without the Helper, macOS lets ChiBeChi act only on your own Processes: an action on a Protected Process sends nothing, says it needs the Helper and offers to install it.

Double-click a Process, select it and click Process Detail, or click a Process in a top list to open its Process Detail. It shows the command line, the Processes around it in the parent/child tree (click one to open its detail), its memory (footprint, resident and compressed), page faults and context switches, every thread with its own CPU use, every open file, and, under Network, how fast it downloads and uploads, its Listening Ports with their Exposure and its Connections, live. Environment variables show only after you click to see them, because they can hold passwords and keys, and ChiBeChi never saves them. The same Process Actions are at the top. macOS hides most of this for other users' Processes, so those parts say "needs the Helper". With the Helper, ChiBeChi shows them too, if your account is an admin account (the environment of another user's Process can hold that user's secrets). The same goes for the Network part of another user's Process, which asks the Helper only while it shows. macOS leaves out the environment of its own programs, and of some others, even for the Helper. That part then says that macOS did not give it. Click Back or a page in the sidebar to close it. ChiBeChi reads Process Detail only while it is open.

The window opens on the Overview. It says what the Mac is doing now in plain sentences, such as "Google Chrome uses the most CPU. Memory pressure is high. Google Chrome uses 38% of memory. The GPU, disk and network are idle.", and shows the Finding that slows the Mac the most, when the Diagnosis has one. It names the App that uses the most memory only while memory pressure is high, and then says when that share counts a Process ChiBeChi reads only once every 5 seconds (see the Processes page). Without the Helper, macOS hides the CPU use of other users' Processes, so the summary then names the top CPU user "of the Processes ChiBeChi can read". Below are tiles for the CPU, memory, GPU, disk, network and Sensors with their main values and Levels; click a tile, or the Finding, to open its page. Then come total CPU load and the 5 Processes that use the most CPU. To save CPU time while this page is open, ChiBeChi looks for new Processes and reads the Sensors and each Process's GPU use only once every 5 seconds, and the page says so. A Process that ended still leaves the list within a second. The whole page follows the time range in the toolbar: in a past range the summary and the tiles show the averages History saved for that time, and the Finding is the one that slowed the Mac the most in it.

The Diagnosis page answers "why is this Mac slow?" with Findings, the one that slows the Mac the most first. Fixed rules look at the last 10 minutes of Samples, on the Mac itself: Diagnosis makes no network requests and uses no AI. The CPU check fires when the CPU stays at its limit, or when one App or Process keeps at least one core busy and uses most of the CPU, such as a runaway Process. The memory check fires when memory pressure is yellow or red, or when swap keeps growing. The GPU check fires when the GPU stays at its limit. The disk check fires when one Process keeps the disk busy, or when less than 10% of the startup volume is free. The heat check fires when macOS says the Mac is hot and the processor runs below its top speed while it has work to do; a lower clock speed alone never counts, because a busy chip also slows down when it shares its power among many cores. The background-job check fires when a normal job of macOS keeps busy (Spotlight indexing, a Time Machine backup, a software update or photo analysis), names the job and says the slowness is temporary. It finds these jobs only by their programs on the system volume, never by name alone. A cause must last 30 seconds to count, so a short peak while an App opens is not a Finding. Each Finding names the App or Process behind it, shows the numbers, the top users and a small chart of the last 10 minutes, explains the cause in plain words and says when the slowness started ("Slow since 14:02, for 4 minutes"). Its next step is a button such as "Quit Google Chrome", which goes through the same checks and confirmations as the Processes page, or one such as "Open Storage settings", which opens that pane of System Settings and changes nothing by itself. A part of macOS that must keep running, such as `kernel_task`, gets no such button: the Finding says that you cannot quit it. ChiBeChi never acts on its own. When no check finds anything, the page says so. A Finding whose App and Process numbers count a Process that ChiBeChi reads only once every 5 seconds (see the Processes page) says that they can be up to 5 seconds old.

When `launchd` holds a port for a service, such as File Sharing on port 445, the row names the service it is likely for. ChiBeChi finds it offline in launchd's service definitions and never runs anything they name. It is a likely match, not proof: macOS does not say which definition launchd used. Instead of Quit or Force Kill, the row tells you how to close the port, with a button that opens the System Settings pane for it. A service another App added points to Login Items & Extensions. When more than one definition asks for the same port, ChiBeChi lists them all and links to no pane, because it cannot tell which one it is.

"Hide System Processes" is on by default on the Ports page, and ChiBeChi remembers it apart from the Processes page. A chip shows how many ports it hides and how many of them are open to the network; click it to show them. A port `launchd` holds is hidden only when it is open to this Mac only, ChiBeChi could read every service definition, and only one definition, which ships with macOS, asks for it. So a port open to the network is never hidden. ChiBeChi reads only the LaunchDaemons and LaunchAgents folders: a service another App keeps inside its own bundle, or loads from another folder, is not seen there, so it can be hidden when it uses this Mac only on the same port as a macOS service. The chip still counts it.

Settings has a switch to show host names on the Ports page, off by default. With it on, ChiBeChi asks your DNS server for the name of each address a Connection goes to, in the background, and shows it after the address, cut from the left when it is long, with the whole name in a tooltip. With it off, ChiBeChi sends no DNS queries for Connections. Names stay in memory only.

ChiBeChi is light or dark as your Mac is. To keep it light or dark whatever the Mac uses, open Settings (Cmd-,) and pick Light or Dark under Appearance. Every open window changes at once, and ChiBeChi remembers the choice. It covers ChiBeChi only, never the Mac's own setting. Pick System to follow the Mac again.

To change the colors of the Levels, open Settings and pick Classic, Bold, Traffic light, Neon, Sunset or Candy under Level colors. They show everywhere ChiBeChi shows a Level. Under Charts, pick how they fill a chart: Strip only keeps them in the narrow strip beside it, Bands colors the full width, Under the line colors the area below the values, and the last choice does both. ChiBeChi starts with Classic and Strip only. Every open window changes at once, and ChiBeChi remembers both choices. This README calls the Levels green, yellow and red, as Classic does; with other colors, yellow can be orange and red can be pink. Each Level keeps its name and its pattern with every choice, and tests check all the colors for color-blind users.

ChiBeChi has three icons: Che, the Persian letter چ and the first letter of its name; What?, a question mark that is also a gauge; and Curious, a small Mac that looks around. Pick one under Icon in Settings, and the Dock and the app switcher show it at once. ChiBeChi remembers the choice. macOS lets an app change its icon only while the app is open, so Finder always shows Che, and so does the Dock after ChiBeChi quits.

The CPU, Memory, GPU, Disk and Network pages each list the 5 Processes that use the most of what the page shows. To see more, pick 10 or 20 in the menu next to the title of a list. The choice counts for the lists on all these pages, and ChiBeChi remembers it. It works for a past moment too, with at most the 20 Processes that History saved for each resource. The Overview always shows 5. A longer list takes a little more CPU time, because ChiBeChi draws it again at each Sample.

ChiBeChi takes a Sample and redraws at the update rate: every second by default. To change it, open Settings (Cmd-,) and pick 0.5, 1, 2 or 5 seconds. ChiBeChi remembers the choice. While its window is hidden (minimized, covered or behind a locked screen), ChiBeChi stops drawing but keeps taking Samples at that rate. While its window is closed, it takes one only every 5 seconds, to save CPU time, and one at once when you open the window again. Hidden or closed, it also stops the reads that only its pages show, such as the network use of each Process; they start again when you come back, with the first values at the next Sample.

ChiBeChi saves its Samples as History in `~/Library/Application Support/ChiBeChi/history.sqlite` while it runs: total CPU load of every Sample for 24 hours, and 1-minute averages of the Overview's values for 30 days, plus the top 20 Processes for CPU and for memory and the top Finding at the end of each minute. Samples go to the file every 10 seconds, to spare the disk, so a crash or a Force Kill can lose up to the last 10 seconds, and the averages of the minute in progress; Quit saves both. So that a quick restart can finish that minute, Quit also saves the averages of every Process in it, not only the top 20; they are deleted when ChiBeChi next records a new minute. When the Mac's clock goes back, the minutes already saved keep their averages and Processes. After a jump forward in time (a Mac that was off or asleep, or a clock set wrong), data that is now too old stays until ChiBeChi has recorded for another hour, so a clock that is wrong for less than that deletes nothing too early. While the window is closed, ChiBeChi takes a Sample only every 5 seconds, so a 10-second point of the 1 hour chart then averages one or two Samples, not ten. History stays under about 500 MB, deleting the oldest minutes first. It never saves Ports, Connections or remote addresses, and a value macOS did not give stays marked as unavailable, never 0. Closing the window keeps ChiBeChi running and recording; click its Dock icon or choose Window > ChiBeChi to bring the window back, and press Cmd-Q to stop it. If you use a tool that quits apps when their last window closes, add ChiBeChi to its exceptions. Turn on "Open at login (hidden)" in Settings to start recording, with no window, when you log in.

The toolbar above every page picks the time range: Live, 1 hour, 24 hours or 30 days. Live shows the last 60 seconds. The other ranges show History, as 360 averages that each cover 10 seconds, 4 minutes or 2 hours. A gap in the line means ChiBeChi was not running then, or the Mac was asleep. To answer "what used the CPU at 3 a.m.?", pick 24 hours and click the chart at 3 a.m.: a mark shows the moment, and the top list and the Processes page show the Processes that used the most CPU and memory in that minute. A page with live data only says "Live only" in the toolbar. History has chart points for total CPU load only so far, so the other CPU charts say so for a past range, and the Diagnosis, Memory, GPU, Disk, Network and Sensors pages are "Live only" for now. A past range reads History once a minute, so it costs less than Live.

Once a day, ChiBeChi asks GitHub Releases if a newer version exists. When one does, the main window shows a notice with a link to its release page. ChiBeChi never downloads or installs anything, and the request carries no data about you or your Mac. To turn it off, open Settings and switch off "Check for a new version once a day". The bottom of the sidebar shows the version you run, and "Check for updates" there asks at once, also with that switch off. The answer shows in the same place for up to a day: that you have the latest version, that a newer one is available with a link to its release page, or why ChiBeChi could not check. With that switch and the host names switch off, ChiBeChi makes no network requests, unless you click "Check for updates". ChiBeChi sends no telemetry, analytics or crash reports.

The Sensors page shows the temperature of the chip, its CPU cores, its GPU and the SSD, each fan's speed, and the power the CPU, GPU, memory and whole Mac use, on the same kind of live chart. While the page is closed, ChiBeChi reads the Sensors only once every 5 seconds, so that part of a chart has steps. On a Mac laptop it also shows the battery's charge, health, cycle count, charger power, time left and temperature. ChiBeChi reads all of this without admin rights and never changes a hardware setting. A value this Mac does not report is marked as unavailable, with the reason, never shown as 0.

The GPU page shows GPU load, clock speed and power on live charts, each with its own Levels, and lists the 5 Processes that use the most GPU. The Processes page has a GPU column too. macOS gives GPU use for every Process, so the GPU column is filled for Protected Processes as well. To save CPU time, ChiBeChi reads the GPU time of a Process that has not used the GPU for 5 seconds only once every 5 seconds. While the Overview is open, it does so for every Process. That GPU use then shows in grey, with a note on hover that it can be up to 5 seconds old.

The Disk page charts disk read and write speed, shows the used and free space of each volume, and shows SSD health (wear level and total data written) when the Mac's SSD reports it, which needs no admin password. It lists the 5 Processes that read the most and the 5 that write the most. macOS hides the disk use of Protected Processes, so without the Helper these lists rank only your own Processes and say how many they leave out.

The Network page shows download and upload speed on live charts, how much the Mac downloaded and uploaded since ChiBeChi started, each connected Network Interface (such as Wi-Fi or a VPN) with its speed and totals, and the 5 Processes that download and upload the most. A VPN's data also crosses the Wi-Fi or Ethernet it runs over, so the Mac's speed and totals count it once. The Processes page has Download and Upload columns too. macOS gives normal apps the network use of the user's own Processes only, so for Protected Processes these show "Unavailable" without the Helper (see `docs/adr/0005-per-process-network-own-processes-only.md`). With the Helper, and an admin account, they show values too. For those Processes ChiBeChi does not count the last data of a connection that closed since the last Sample, so a very short download can be missing. Reading each Process's network use costs CPU time, so ChiBeChi reads it only while the Network page, the Processes page or the Network part of Process Detail is open. The first speeds show one second after you open it.

When the Mac uses Wi-Fi, the Network page also shows a Wi-Fi section: signal strength and noise with green, yellow and red Levels, link speed, channel and IP addresses. ChiBeChi reads these only while the Network page is open, about every 3 seconds, and never saves them. macOS gives the network name only to Apps that may use Location, so ChiBeChi asks for Location permission only when you click "Show network name". If you said no, or Location Services is off, the section explains why the name is missing and opens the right System Settings pane. The section is hidden when Wi-Fi is off or not connected.

The Ports page lists every Listening Port (a port where a Process waits for others to connect) and every Connection over TCP and UDP, IPv4 and IPv6, with the App and Process that own it. Each Listening Port shows its Exposure: "This Mac only" when it listens on a loopback address, or "Open to network", highlighted, when other devices can reach it. Connections show the remote address as numbers, their state, bytes in and out and how long ago they opened. Type a port number in the search box to see its owner at once, and select a row to Quit or Force Kill the owner with the usual confirmation. Ports data is live only: ChiBeChi never saves it. Without the Helper, macOS shows ChiBeChi only the ports of your own Processes, and the page says so. With the Helper, and an admin account, the page also lists the ports of Protected Processes (root, `launchd` and system accounts), with the same Exposure, labels and hiding. In a standard account the page says that those ports need an admin account. The Helper reads the socket list only while the Ports page shows, and says when a very long list was cut short.

Everything works from the keyboard. Tab and Shift-Tab move the focus, which always shows as a ring. In the sidebar, the arrow keys move and Return opens the page; Cmd-1, Cmd-2 and so on open the pages from the top, as the View menu shows. Cmd-F goes to the search box. In the Processes and Ports tables, the arrow keys, Home, End, Page Up and Page Down move the selection, and Return does what a double-click does: it opens or closes an App's row, or opens Process Detail (in Ports, that of the port's owner). In the Processes table, Right and Left open and close an App's row. Under each table, ChiBeChi writes what the cells of the selected row say on hover, such as why a value is unavailable. The same keys move through the lists of Process Detail and pick a moment on a chart of a past time range. Return or Space presses the focused button, so every Process Action works from the keyboard. Its confirmation opens with Cancel focused, and Return presses the focused button, so a stray Return never confirms a Force Kill: press Tab to reach the action's button, then Return or Space. Escape cancels. Cmd-W closes a window, Cmd-M minimizes it and Cmd-H hides ChiBeChi. Levels differ by more than color: green is plain, yellow has diagonal lines and red has a fine check, and the legend and the current value give each Level's name in words.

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

Slow tests are skipped by default. CI runs them all. The first command runs the slow live tests. The second measures ChiBeChi's own CPU use at the 1-second update rate for 60 seconds, in a release build because that is what users run, and fails above 1%:

```sh
cargo test --workspace -- --include-ignored --skip sampling_at_the_1_second_update_rate_uses_under_1_percent_cpu
cargo test -p chibechi --release --test cpu_budget -- --include-ignored
```

To record new Samples from your Mac into a test file (one Sample per second):

```sh
cargo run -p chibechi --example record_samples -- samples.jsonl 70
```

To catch a real slowdown as it happens, turn on record mode under Developer in Settings. While it is on, the app saves every Sample to a new file in `~/Library/Application Support/ChiBeChi/Recordings/`. These files hold the name, path and user of every Process, so remove the Processes before you commit one as a test fixture: `jq -c "del(.processes)" samples.jsonl`. Each Process's network use is in them only for the Samples taken while the Network page, the Processes page or the Network part of Process Detail was open.

## Dependency check

On the 1st of each month, `.github/workflows/audit.yml` runs `cargo audit`, which compares `Cargo.lock` with the [RustSec](https://rustsec.org) list of security advisories. It fails for a vulnerability and for an unsound crate. An unmaintained or a yanked crate only gives a warning in the log. The settings are in `.cargo/audit.toml`. To start it by hand, run `gh workflow run audit.yml`. To run it on your Mac, install the version that `audit.yml` names (`cargo install cargo-audit --version <version> --locked`), then run `cargo audit`.

When it fails:

1. Read the log of the step "Check Cargo.lock". Each entry names the crate, the advisory (`RUSTSEC-...`), the version with the fix, and what brings the crate in. Entries with "Warning: unmaintained" or "Warning: yanked" are not the cause. If the log shows no advisory, the runner or the network failed: run it again.
2. Read the advisory. A flaw in a crate of the Helper is urgent, because the Helper runs as root: `cargo tree -p chibechi-helper -i <crate>` shows if the Helper uses it.
3. If a version with the fix exists, run `cargo update -p <crate> --precise <version>`. Look at the diff of `Cargo.lock`, because cargo can move other crates too. Then write the license notices anew (`UPDATE_LICENSE_NOTICES=1 cargo test -p chibechi-helper --test license_notices`), run the tests and open a PR.
4. If cargo refuses that version, another crate holds the old one back. Update that crate. If it is gpui or gpui-component, the fix needs a new pinned revision, which can break the API (`docs/adr/0003-gpui-ui-toolkit.md`).
5. If no update fixes it, find out if the flaw can reach ChiBeChi. `cargo tree -i <crate>` on a Mac finds nothing for a crate that only other systems use. If it cannot reach ChiBeChi, add the advisory's ID to `ignore` in `.cargo/audit.toml`, with the reason. If it can, open an issue and leave the check red until it is fixed.

After each update of gpui or gpui-component, try to take the IDs out of `ignore` again.

## Contribute

To help with ChiBeChi, read [how to contribute](CONTRIBUTING.md) and the [code of conduct](CODE_OF_CONDUCT.md).

## Support ChiBeChi

If you like ChiBeChi and want to help, you can support it here:

- [Sponsor on GitHub](https://github.com/sponsors/mohokh67)
- [Buy me a coffee](https://buymeacoffee.com/mohokhaleqi)

## License

ChiBeChi is licensed under the GNU General Public License, version 3 or (at your option) any later version. See [LICENSE](LICENSE). The typefaces in `crates/app/fonts` (Geist, Geist Mono and Instrument Serif) have their own license, the SIL Open Font License 1.1, which is in the same folder. The Rust libraries built into the app have their own licenses too: `bundle/licenses` has their texts, and the app has a copy in `Contents/Resources/Licenses`.
