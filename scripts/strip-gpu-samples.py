"""Strip a recorded Sample file down to what the GPU tests need.

Usage:
    cargo run -p chibechi --example record_samples -- raw.jsonl 8
    python3 -I scripts/strip-gpu-samples.py raw.jsonl crates/core/tests/fixtures/gpu.jsonl

Keeps timestamp, cpu and gpu, and only the System Processes (path under
/System, /usr except /usr/local, /bin or /sbin) that belong to another user
and used the GPU in some Sample, plus launchd. So no account name, App name
or home folder path of the user who recorded it stays in the file.
"""

import getpass
import json
import sys

SYSTEM_PREFIXES = ("/System/", "/usr/", "/bin/", "/sbin/")


def is_system(process, me):
    path = process.get("path", {})
    path = path.get("available") if isinstance(path, dict) else None
    if not isinstance(path, str):
        return False
    if path.startswith("/usr/local/"):
        return False
    return path.startswith(SYSTEM_PREFIXES) and process.get("user") != me


def used_gpu(process):
    gpu = process.get("gpu_percent", {})
    return isinstance(gpu, dict) and (gpu.get("available") or 0) > 0


def main():
    source, target = sys.argv[1], sys.argv[2]
    me = getpass.getuser()
    with open(source) as file:
        samples = [json.loads(line) for line in file]
    # launchd stays as a Process that never uses the GPU.
    gpu_pids = {1}
    for sample in samples:
        for process in sample.get("processes", {}).get("available", []):
            if used_gpu(process):
                gpu_pids.add(process["pid"])
    lines = []
    for sample in samples:
        processes = sample.get("processes", {})
        if isinstance(processes, dict) and "available" in processes:
            processes = {
                "available": [
                    process
                    for process in processes["available"]
                    if is_system(process, me) and process["pid"] in gpu_pids
                ]
            }
        kept = {
            "timestamp": sample["timestamp"],
            "cpu": sample["cpu"],
            "gpu": sample["gpu"],
            "processes": processes,
        }
        lines.append(json.dumps(kept, separators=(",", ":")))
    with open(target, "w") as file:
        file.write("\n".join(lines) + "\n")


main()
