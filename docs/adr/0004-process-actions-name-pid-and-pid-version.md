# Process Actions name a Process by PID and PID version

A Process Action names its Process by PID and PID version together, and the kernel checks both as it delivers the signal (`proc_signal_with_audittoken`). macOS gives a PID to a new Process once the old one ends, and the user may click seconds or minutes after the Sample they saw (a confirmation can stay open). With a PID alone, ChiBeChi could Force Kill a Process the user never picked. The PID version changes when a PID goes to a new Process and when a Process runs another program, so a stale target gets ESRCH and nothing is sent. Every Process in a Sample carries its PID version, read with the private `proc_pidinfo` flavor `PROC_PIDUNIQIDENTIFIERINFO`, which works for every Process without root.

## Considered Options

- **`kill()` after checking start time and path again**: still a race between the check and the signal, and the start time is known only for the user's own Processes.
- **An audit token from `task_name_for_pid`**: fails for other users' Processes (KERN_FAILURE for `launchd` on macOS 27.3).

## Consequences

- Two macOS interfaces without public documentation: `proc_signal_with_audittoken` (declared in `libproc.h`) and flavor 17 (private header). Both sit behind the Platform, so a break stays in one place. The live suite checks both on every CI run.
- A Process with no PID version (an old Sample file, or a Process that changed hands while it was read) is never acted on.
- The Helper (#10) must take the PID and PID version and send the signal the same way as root.
