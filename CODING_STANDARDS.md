# Coding standards

Rules that no linter or formatter checks. `AGENTS.md` has the crates and the rules for every change, and points at the area files in `docs/agents/`, which have the code layout and the macOS gotchas.

- Use the terms of `GLOSSARY.md` in names, comments and texts.
- A value that cannot be read is `Value::Unavailable(reason)`, never 0. A partial total counts as one that cannot be read, unless the text next to it says what is missing.
- The core makes no macOS calls. A macOS call goes in `MacPlatform` or `chibechi-helper`. Put rules and arithmetic in the core, where `FakePlatform` tests them.
- Match a Process by PID and PID version, never by PID alone (ADR 0004).
- Take the difference of growing counters for each source (socket, disk, client), with `saturating_sub`, and add up afterwards.
- Read data that costs CPU time only while a page shows it, behind a `Monitor::watch_...` switch that only `OnShow::watches` decides, and leave it off while no window is in view. Check the switch before any walk over every Process, so other pages pay nothing.
- A Sample is read with the Monitor free. The sampling thread never holds it across a macOS call, a file or a Helper request, and what the user did meanwhile wins over the Sample that comes in (`sampling.rs`).
- The main thread reads no History: a read runs in the background with no lock held, the page shows what it showed before until it ends, and a new pick drops the answer of the read before it.
- A value that a Sample keeps from an earlier read carries a mark of that. Every place that shows it says how old it can be, and an average counts each read once.
- A rule that counts time goes by Sample timestamps, never by a number of Samples: the time between two Samples changes with the update rate and when the main window opens or closes. Test it with Samples 1 and 5 seconds apart. A Sample comes up to 10% of a step early or late, so compare a time of whole steps with `read_is_due` or `shortest_gap`, not with `>=`.
- A view that keeps its drawing (`Still`) has everything it shows in its content, and gets its content after every change and every Sample. Test that new content shows in the next frame.
- An element ID holds no value that can change while the element shows, such as a number the user picks: gpui keeps the keyboard focus and an open menu by ID.
- Test a slower read from both sides: what is read less often, and what must still be read on every Sample.
- The Helper trusts nothing the app checked. A new request takes the least input possible, refuses unknown fields, checks the caller on the Helper's side, has a size limit that a test checks, and keeps nothing between requests.
- Say in a `// SAFETY:` comment why each `unsafe` block is sound.
- A test uses the public API and has a name that says the rule it checks. It touches only Processes, sockets and files it made itself, and never reaches the internet.
- A step in `docs/release-checklist.md` names exactly what shows, such as the pane that opens or the words of a note, so that a wrong result cannot pass. Check those words in the source. A check that changes a setting of the Mac ends with changing it back.
- Judge a change to CPU cost by cycles, with both builds running at the same time (`sample_costs`), never by CPU percent alone.
- Build pages from `surface.rs` (`bar`, `title`, `section_title`, `card`, `card_title`, `value`). Write no color, typeface or corner size in a page: they come from there or from the theme, which `palette.rs` sets.
- Name a Level in a text by its name ("Busy"), never by a color: the user picks the colors of the Levels in Settings.
- A row that can get longer than its box wraps (`flex_wrap`), and text of unknown length can shrink (`min_w_0`, `truncate`). Check it in the smallest window and in both appearances.
- A label on a scale names the exact value of its line. Pick the lines so that no label needs rounding (`Unit::chart_scale`).
- CI must report on each PR. Do not limit its `pull_request` trigger to some types or paths, and put no `if` on the `ci` job: a required check that does not run blocks the merge, and one that is skipped counts as passed.
