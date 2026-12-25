# Per-Process network use comes from NetworkStatistics, for the user's own Processes only

ChiBeChi reads how fast each Process downloads and uploads from Apple's private NetworkStatistics framework, the source `nettop` uses, loaded with `dlopen` when ChiBeChi starts. It needs no root. But on macOS 27.3 the kernel shows an app the sockets of other users only if the app has Apple's private `com.apple.private.network.statistics` entitlement, which `nettop` and `netstat` have (`codesign -d --entitlements -`) and a third-party app cannot get. So the Download and Upload columns are filled for the user's own Processes, and for Protected Processes they are `NeedsHelper`, never 0. This takes back the line in ADR 0002 that said per-Process network use needs no Helper; that was true only for `nettop` itself.

Each Process's bytes are the sum of the framework's Wi-Fi, wired and cellular byte counters of its sockets. Those counters leave loopback out by design. The plain `rxBytes` and `txBytes` counters include loopback, and the socket's description, which says whether it is on loopback, can be out of date (it is read once, maybe before the socket connects).

## Considered Options

- **Run `nettop -L` and parse its output**: sees every user's sockets, but the logging mode spins at about 125% CPU on macOS 27.3, far over the 1% budget.
- **The `net.inet.tcp.pcblist_n` and `udp.pcblist_n` sysctls** (what `netstat -anvb` reads): without the entitlement they return a header and no sockets.
- **The `com.apple.network.statistics` kernel control directly** (what the framework wraps): the same own-user limit, more layout code to keep up with macOS, and no report for a socket that closes between Samples unless every close is followed. The framework reports a closing socket's final counts, so short downloads still count.

## Consequences

- Without the Helper, the top 5 Processes by network rank only the user's own Processes, and the list says how many it could not rank. System services that move a lot of data, such as `nsurlsessiond`, iCloud sync and software updates, are Protected Processes and are not ranked.
- Nobody has checked yet that the Helper sees other users' sockets as root. The Helper ticket (#8) must check it before it fills these columns.
- A private framework can change in any macOS release. The calls and keys sit behind the Platform, a missing symbol makes the values unavailable instead of stopping ChiBeChi, and the live suite checks them on every CI run.
- Querying every socket takes about 2 ms of CPU per Sample (about 135 sockets on the Mac where it was measured).
