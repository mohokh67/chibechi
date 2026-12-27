# Opt-in privileged helper for Protected Processes

macOS refuses a normal app CPU, memory, disk I/O, energy, open files and command line for any Process owned by another user (checked on macOS 27.3: `proc_pidinfo`, `proc_pid_rusage`, `PROC_PIDLISTFDS` and `KERN_PROCARGS2` all fail with EPERM/EINVAL for `launchd`, `mds` and `WindowServer`). `ps` and `top` see everything only because they are setuid root, and Activity Monitor reads from a root system service. So ChiBeChi ships an optional root Helper, installed once with admin approval, that reads Protected Process data and performs Process Actions on them. ChiBeChi still works without it, in Limited Mode, and marks the missing data instead of hiding it.

## Considered Options

- **No helper**: about half the process table (every Protected Process) would show no CPU, memory, disk or energy data. This breaks the "complete list" goal.
- **Parse the setuid `top` tool**: gives CPU and memory for every Process, but still no disk I/O, open files or command line, and text parsing can break with any macOS release.
- **Admin password prompt per action**: covers Process Actions only, not data.

## Consequences

- The Helper needs Developer ID signing, and it must accept requests only from the signed ChiBeChi app, because it is a root service that stops Processes on request.
- Even the Helper cannot read memory region maps (like `vmmap`): `task_for_pid` fails even for the user's own Processes while System Integrity Protection is on. Process Detail shows memory sizes, not regions.
- GPU time does not need the Helper: it is readable without root. Per-process network does for other users' Processes: the network statistics show a normal app only its own user's sockets (ADR 0005), so the Helper also reads the socket list and the bytes each socket moved as root. Those are more Protected Process data reads, not a new job.
