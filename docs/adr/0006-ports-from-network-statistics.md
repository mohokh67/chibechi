# Ports come from the network statistics kernel control

The Ports page reads every TCP and UDP socket from the network statistics kernel control (`com.apple.network.statistics`, the source of `nettop` and `netstat -anv`), not from the `pcblist` sysctls or libproc. Checked on macOS 27.3, an app that is not part of macOS sees in the `net.inet.tcp.pcblist` and `pcblist_n` sysctls only its own sockets, and libproc refuses other users' Processes. The kernel control gives every socket of the user's own Processes, each with its PID, bytes in and out, when it opened, and an id that stays the same while the socket is open. Reading about 130 sockets and building the Ports rows costs about 1 ms per Sample in a debug build. The control has no public header; its messages and layouts come from XNU's `bsd/net/ntstat.h`.

Even the kernel control shows a normal app no sockets of other users (root, `_mdnsresponder`), so in Limited Mode the Ports page lists only the user's own Processes and says that the ports of Protected Processes need the Helper. `netstat` and `sysctl` see every socket when the user starts them, but when ChiBeChi starts them they see nothing either, so running them is no way around it.

## Considered Options

- **`pcblist` sysctls**: the public `struct xtcpcb` layout, but only the caller's own sockets on macOS 27.3, and no PID in the old layouts.
- **libproc (`PROC_PIDFDSOCKETINFO` per Process)**: one call per file of every Process, and EPERM for other users' Processes.
- **Run `netstat -anv` and parse its text**: from ChiBeChi it lists nothing, and text output can change with any release.

## Consequences

- A private interface: a macOS update can change a layout. The reader checks every length and address family, and a layout it does not know makes the socket list `Unavailable(MacOsError)`, never wrong numbers. The live suite checks it on every CI run.
- The acceptance rule "sockets of Protected Processes appear in Limited Mode too" (#18) cannot be met without root. The Helper reads the socket list as root with the same reader (`Request::ReadSockets`) and gives it to the app. It gives it only to root or an admin, like Process Detail (ADR 0008): the list shows where every user's Processes connect. Each request opens its own connection to the control and closes it, so the Helper keeps nothing between requests; a socket's id there comes from what stays the same while it is open (protocol, addresses, PID, open time), so it stays the same from read to read. The app takes from it only the sockets of Protected Processes and keeps its own read for every other Process. A cut list keeps Listening Ports first, then Connections.
- The control names a socket's PID, not its PID version, and PIDs are reused. It also gives the unique id (`upid`) of the Process that PID named, which macOS gives to no other Process until the Mac restarts. Each read (the app's and the Helper's) reads, once per PID, the unique id and PID version of the Process that has the PID now, and keeps the PID version only when the unique ids match. A socket gets an owner only when its PID and that PID version match a Process of the Sample (ADR 0004). Without a match it has no owner for that Sample, never the wrong one.
- Samples read the socket list only while the Ports page or the network part of Process Detail shows (`Monitor::watch_ports`), and ask the Helper only while the Ports page or the network part of a Protected Process shows (`Monitor::watch_protected_ports`), so it costs no CPU time on other pages.
- The network bytes of Protected Processes come from the same control, through the Helper (ADR 0005).
