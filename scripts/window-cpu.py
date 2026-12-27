"""Measure the CPU use of a running ChiBeChi, with its main thread apart.

Usage:
    python3 -I scripts/window-cpu.py PID [SECONDS]

SECONDS is 60 by default. Read-only, and needs no sudo for your own Process.
Start a release build, open the page to measure, leave its window where it can
be seen and take the PID from the build you started (`pgrep` also finds other
copies). macOS draws nothing for a window that is hidden, covered, or on a
locked or sleeping screen, and then the main thread reads near 0.

Prints the CPU use of the main thread (it lays out and draws the window), of
the other threads (they take the Samples) and of the whole Process, in % of one
core, with the instructions and cycles per second. A busy Mac runs its cores
faster and then the percent reads lower, so compare two builds by instructions,
and by percent only at a similar load average.

How a thread that ends during the run is counted: the total comes from the
Process's own counters, which keep the time of ended threads, and the other
threads are the total less the main thread. Each thread is also followed by its
ID, once a second. "Not seen" is the time of the total that no followed thread
explains: what threads used after their last read before they ended. It is part
of the other threads. It is also the check of the threads against the whole
Process, so a value clearly below 0 means that the reading is wrong.
"""

import ctypes
import os
import sys
import time

# From macOS's <sys/proc_info.h>, <sys/resource.h> and XNU's private
# proc_info_private.h (the thread ID list).
PROC_PIDTHREADID64INFO = 15
PROC_PIDLISTTHREADIDS = 28
RUSAGE_INFO_V4 = 4

libc = ctypes.CDLL("/usr/lib/libSystem.B.dylib", use_errno=True)
libc.proc_pidinfo.argtypes = [
    ctypes.c_int,
    ctypes.c_int,
    ctypes.c_uint64,
    ctypes.c_void_p,
    ctypes.c_int,
]


class Timebase(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]


class ThreadInfo(ctypes.Structure):
    """struct proc_threadinfo. Its times are in nanoseconds."""

    _fields_ = [
        ("user_time", ctypes.c_uint64),
        ("system_time", ctypes.c_uint64),
        ("numbers", ctypes.c_int32 * 8),
        ("name", ctypes.c_char * 64),
    ]


class Usage(ctypes.Structure):
    """struct rusage_info_v4. Its times are in Mach ticks."""

    _fields_ = [
        ("uuid", ctypes.c_uint8 * 16),
        ("user_time", ctypes.c_uint64),
        ("system_time", ctypes.c_uint64),
        ("skipped", ctypes.c_uint64 * 27),
        ("instructions", ctypes.c_uint64),
        ("cycles", ctypes.c_uint64),
        ("skipped_end", ctypes.c_uint64 * 4),
    ]


def stop(message):
    sys.exit(f"window-cpu.py: {message}")


def failed(pid):
    stop(f"cannot read Process {pid}: {os.strerror(ctypes.get_errno())}")


def nanoseconds_per_tick():
    timebase = Timebase()
    libc.mach_timebase_info(ctypes.byref(timebase))
    return timebase.numer / timebase.denom


def process_usage(pid):
    usage = Usage()
    if libc.proc_pid_rusage(pid, RUSAGE_INFO_V4, ctypes.byref(usage)) != 0:
        failed(pid)
    return usage


def thread_times(pid):
    """The CPU time of each thread that runs now, in seconds, by thread ID."""
    ids = (ctypes.c_uint64 * 4096)()
    size = libc.proc_pidinfo(
        pid, PROC_PIDLISTTHREADIDS, 0, ctypes.byref(ids), ctypes.sizeof(ids)
    )
    if size <= 0:
        failed(pid)
    times = {}
    for thread in ids[: size // 8]:
        info = ThreadInfo()
        size = ctypes.sizeof(info)
        read = libc.proc_pidinfo(
            pid, PROC_PIDTHREADID64INFO, thread, ctypes.byref(info), size
        )
        # A thread that ended since the list was read is left out.
        if read == size:
            times[thread] = (info.user_time + info.system_time) / 1e9
    return times


def main():
    if len(sys.argv) not in (2, 3):
        stop("usage: python3 -I scripts/window-cpu.py PID [SECONDS]")
    try:
        pid = int(sys.argv[1])
        seconds = int(sys.argv[2]) if len(sys.argv) == 3 else 60
    except ValueError:
        stop("PID and SECONDS must be whole numbers")
    if seconds < 1:
        stop("SECONDS must be at least 1")

    tick = nanoseconds_per_tick() / 1e9
    load = os.getloadavg()[0]
    began = time.monotonic()
    first = process_usage(pid)
    first_times = thread_times(pid)
    if not first_times:
        failed(pid)
    # Thread IDs only grow, so the oldest thread is the one that runs main().
    main_thread = min(first_times)
    last_times = dict(first_times)
    for second in range(1, seconds + 1):
        time.sleep(max(0.0, began + second - time.monotonic()))
        running = thread_times(pid)
        last_times.update(running)
    last = process_usage(pid)
    span = time.monotonic() - began

    ticks = last.user_time - first.user_time + last.system_time - first.system_time
    total = ticks * tick
    # A thread that started during the run counts from 0.
    used = {
        thread: end - first_times.get(thread, 0.0)
        for thread, end in last_times.items()
    }
    main_used = used[main_thread]
    unseen = total - sum(used.values())
    ended = len(last_times.keys() - running.keys())

    def percent(cpu_seconds):
        return f"{100 * cpu_seconds / span:6.3f}%"

    print(f"PID {pid}, {span:.0f} s, load average {load:.1f} to {os.getloadavg()[0]:.1f}")
    print(f"main thread    {percent(main_used)}  {1000 * main_used / span:6.2f} ms/s")
    others = total - main_used
    print(f"other threads  {percent(others)}  {1000 * others / span:6.2f} ms/s")
    print(f"total          {percent(total)}  {1000 * total / span:6.2f} ms/s")
    print(f"not seen       {percent(unseen)}  ({len(last_times)} threads followed, {ended} ended)")
    instructions = (last.instructions - first.instructions) / span / 1e6
    cycles = (last.cycles - first.cycles) / span / 1e6
    print(f"whole Process  {instructions:.1f} M instructions/s, {cycles:.1f} M cycles/s")


main()
