# Per-Process network use comes from NetworkStatistics, and from the Helper for Protected Processes

ChiBeChi reads how fast each Process downloads and uploads from Apple's private NetworkStatistics framework, the source `nettop` uses, loaded with `dlopen` when ChiBeChi starts. It needs no root. But on macOS 27.3 the kernel shows an app the sockets of other users only if the app has Apple's private `com.apple.private.network.statistics` entitlement, which `nettop` and `netstat` have (`codesign -d --entitlements -`) and a third-party app cannot get. So the app itself fills the Download and Upload columns only for the user's own Processes. Without the Helper, they are `NeedsHelper` for Protected Processes, never 0. This takes back the line in ADR 0002 that said per-Process network use needs no Helper; that was true only for `nettop` itself.

Each Process's bytes are the sum of the framework's Wi-Fi, wired and cellular byte counters of its sockets. Those counters leave loopback out by design. The plain `rxBytes` and `txBytes` counters include loopback, and the socket's description, which says whether it is on loopback, can be out of date (it is read once, maybe before the socket connects).

Root is the exception to the entitlement rule. On macOS 27.3 with System Integrity Protection fully on, `root_probe` run with `sudo` (2026-12-27) got byte counts from the framework for 26 Processes that root does not own, and 12 of them moved data in 10 seconds. 2 Processes of root moved data too, and those are Protected Processes in the normal app. The probe has no Apple entitlement. That run did not say how many of the 26 were the user's own; the probe now counts root's Processes, the user's and anyone else's apart. So the Helper reads these bytes for Protected Processes (`Request::ReadTraffic`):

- It reads the `com.apple.network.statistics` kernel control, with the reader it already has for the socket list (ADR 0006), not the framework. The framework needs a manager that lives between requests, with callbacks on its own threads. The control needs one connection per request, so the Helper keeps nothing between requests and runs no new private framework as root. The `root_probe` result above is for the framework. That root sees the same through the control is likely, because the framework wraps it, but nobody has checked it yet. `root_probe` now makes the Helper's own read too (its part 2), so a person can check it with `sudo` and no signed Helper. The check with a signed Helper is in `docs/release-checklist.md`, section 4.
- It gives the total bytes of each socket since it opened, with its PID, PID version and open time, and no address. The app keeps the previous read and takes the difference for each socket. A sum for each Process would drop when a socket closes, and jump when a Process gets a socket that was open before.
- It answers only root or an admin, like the socket list. CPU and memory use goes to every signed caller, because Activity Monitor shows it to every user. But the network statistics are something macOS hides from a standard user, so the stricter rule applies.

## Considered Options

- **Run `nettop -L` and parse its output**: sees every user's sockets, but the logging mode spins at about 125% CPU on macOS 27.3, far over the 1% budget.
- **The `net.inet.tcp.pcblist_n` and `udp.pcblist_n` sysctls** (what `netstat -anvb` reads): without the entitlement they return a header and no sockets.
- **The `com.apple.network.statistics` kernel control directly** (what the framework wraps): the same own-user limit, more layout code to keep up with macOS, and no report for a socket that closes between Samples unless every close is followed. The framework reports a closing socket's final counts, so short downloads still count.

## Consequences

- Without the Helper, the top 5 Processes by network rank only the user's own Processes, and the list says how many it could not rank. System services that move a lot of data, such as `nsurlsessiond`, iCloud sync and software updates, are Protected Processes and are not ranked.
- The app asks the Helper only while a page shows the network use of Protected Processes (the Network page, the Processes page, or the network part of a Protected Process's detail). One read of about 110 sockets took the Helper's code about 0.5 ms and gave a reply of about 13 KB (debug build, run as a normal user).
- For a Protected Process, the bytes a socket moved between the last read and its close are not counted, and neither is a connection that opens and closes between two Samples. So its speed can read too low, never too high. The app's own read does count them for the user's own Processes.
- A standard user keeps "needs the Helper" for these values with the Helper installed too.
- With more than 16,384 sockets open, the Helper gives no byte counts and says so, because a part of them would give speeds that are too low and look right.
- A private framework can change in any macOS release. The calls and keys sit behind the Platform, a missing symbol makes the values unavailable instead of stopping ChiBeChi, and the live suite checks them on every CI run.
- Querying every socket takes about 2 ms of CPU per Sample (about 135 sockets on the Mac where it was measured).
