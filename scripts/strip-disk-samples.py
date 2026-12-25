"""Strip a recorded Sample file down to what the disk tests need.

Usage:
    cargo run -p chibechi --example record_samples -- raw.jsonl 10
    python3 -I scripts/strip-disk-samples.py raw.jsonl crates/core/tests/fixtures/disk.jsonl NAME

Record while one Process of yours, named NAME, reads and writes the disk (for
example a script that syncs each write and reads with the cache off). Keeps
timestamp, cpu and disk, and only two Processes: launchd, a Protected Process
whose disk use macOS hides, and NAME. The recorder's account name and home
folder in NAME's user and path become "alice" and "/Users/alice", so no
personal detail stays in the file.
"""

import getpass
import json
import os
import sys


def anonymous(process, me, home):
    process = dict(process)
    if process.get("user") == me:
        process["user"] = "alice"
    path = process.get("path")
    if isinstance(path, dict) and isinstance(path.get("available"), str):
        process["path"] = {"available": path["available"].replace(home, "/Users/alice")}
    return process


def main():
    source, target, name = sys.argv[1], sys.argv[2], sys.argv[3]
    me = getpass.getuser()
    home = os.path.expanduser("~")
    with open(source) as file:
        samples = [json.loads(line) for line in file]
    lines = []
    for sample in samples:
        processes = sample.get("processes", {})
        if isinstance(processes, dict) and "available" in processes:
            processes = {
                "available": [
                    anonymous(process, me, home)
                    for process in processes["available"]
                    if process["pid"] == 1 or process["name"] == name
                ]
            }
        kept = {
            "timestamp": sample["timestamp"],
            "cpu": sample["cpu"],
            "disk": sample["disk"],
            "processes": processes,
        }
        lines.append(json.dumps(kept, separators=(",", ":")))
    with open(target, "w") as file:
        file.write("\n".join(lines) + "\n")


main()
