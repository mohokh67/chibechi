# ChiBeChi

ChiBeChi is a macOS desktop app that shows everything the Mac is doing (CPU, GPU, memory, disk, network, sensors, and every running program) and lets the user stop or freeze those programs.

## Programs

**Process**:
One running program instance, identified by one PID.
_Avoid_: Task, job, app

**App**:
One `.app` bundle plus every Process it launched, such as helpers and XPC services.
_Avoid_: Application, program

**Protected Process**:
A Process owned by another user, usually root or a system account. Acting on it, or seeing its full metrics, needs admin rights.
_Avoid_: Root process

**System Process**:
A Process whose program ships with macOS itself. It can also be a Protected Process, but neither term implies the other.
_Avoid_: OS process, Apple process, built-in process

**Critical Process**:
A Process that ChiBeChi never acts on, because stopping it crashes the Mac (for example `kernel_task` and `launchd`).
_Avoid_: Essential process, core process

**Process Detail**:
The deep view of one Process: command line, parent/child tree, threads, open files, network connections, memory breakdown and environment.
_Avoid_: Inspector, info window

**Helper**:
The optional part of ChiBeChi, installed once with admin approval, that reads full data for Protected Processes and performs Process Actions on them.
_Avoid_: Daemon, agent, privileged tool

**Limited Mode**:
ChiBeChi running without the Helper. Protected Processes show only partial data, and the missing data is marked.
_Avoid_: Reduced mode, degraded mode, basic mode

## Process Actions

**Process Action**:
Any operation that changes whether a Process runs: Quit, Force Kill, Suspend, Resume or Send Signal. A Process Action on an App applies to all of its Processes.
_Avoid_: Kill (as the general word), cancel, end

**Quit**:
Asks a Process to stop, so it can save work and clean up. The Process may refuse.
_Avoid_: Terminate, close

**Force Kill**:
Stops a Process at once, with no save and no cleanup. The Process cannot refuse.
_Avoid_: Force quit, kill -9

**Suspend**:
Freezes a Process in place without ending it.
_Avoid_: Pause, stop

**Resume**:
Unfreezes a Suspended Process.
_Avoid_: Continue, unpause

**Send Signal**:
Sends any Unix signal the user picks. The expert form of a Process Action.
_Avoid_: Raw signal

## Ports

**Listening Port**:
A port on this Mac where a Process waits for incoming connections.
_Avoid_: Open port, server socket

**Connection**:
One open network link between a local port of a Process and a remote address.
_Avoid_: Socket, session, flow

**Exposure**:
Who can reach a Listening Port: **Open to network** (other devices can connect) or **This Mac only** (only Processes on this Mac can connect).
_Avoid_: Visibility, binding, scope

## Measurements

**Sample**:
One snapshot of every metric at one moment.
_Avoid_: Tick, reading, frame

**History**:
The Samples ChiBeChi saves to disk, so past moments can be looked at again.
_Avoid_: Log, recording, archive

**Level**:
How healthy a metric's value is: green, yellow or red. Each metric sets the values where yellow and red start, and a plain-words name for each Level.
_Avoid_: Severity, status, alert level

## Diagnosis

**Diagnosis**:
ChiBeChi's answer to "why is this Mac slow?", made of ranked Findings.
_Avoid_: Analysis, report, health check

**Finding**:
One detected cause of slowness, with its evidence, a plain-words explanation and a suggested next step.
_Avoid_: Issue, alert, warning, insight

**Background job**:
Work macOS does by itself from time to time, such as Spotlight indexing or a Time Machine backup. It slows the Mac only until it is done. ChiBeChi knows one only by its programs on the system volume.
_Avoid_: Daemon, system task, maintenance

**Thermal state**:
What macOS says about the Mac's heat: nominal, fair, serious or critical. At serious and critical, macOS slows the chip down to make less heat. It is not a temperature.
_Avoid_: Temperature, throttling level

## Hardware

**Sensor**:
A hardware reading on the Mac: a temperature, a fan speed, or the power draw of one component.
_Avoid_: Probe, gauge

**Network Interface**:
One way the Mac connects to a network, such as Wi-Fi, Ethernet or a VPN. ChiBeChi shows the ones that are connected, by the name System Settings gives them.
_Avoid_: Adapter, NIC, link
