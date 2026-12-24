import argparse
import re
import selectors
import subprocess
import time
from pathlib import Path

ROOT= Path(__file__).resolve().parents[1]
KERNEL = ROOT / "target/aarch64-unknown-none/release/kernel"

COMMON_MARKERS = {
    "User page mappings verified",
    "PASS: private stack mappings and frame release",
    "SGI TEST PASSED: CPU1 received SGI",
    "WORK IPI TEST PASSED: CPU1 received Work IPI",
    "SMP BARRIER TEST PASSED",
    "SMP HEAP TEST PASSED",
    "PASS: EL0 SVC x0=0x1234",
    "PASS: timer returned to EL0 and stack survived",
    "PASS: EL0 kernel read denied",
    "Hello from Lych EL0!",
    "S",
    "PASS: syscalls getpid, write and errors",
    "Process 0x0000000000000001 exited with status: 0x0000000000000000",
}

SCHEDULER_MARKERS = {
    "Scheduler check passed on CPU 0x0000000000000000",
    "Scheduler check passed on CPU 0x0000000000000001",
    "PASS: cross-CPU wake permit survived timed sleep",
}

def test_boot_kernel(scheduler_check):
    required = COMMON_MARKERS.copy()
    expected_exits = 5

    if scheduler_check:
        required.update(SCHEDULER_MARKERS)
        expected_exits = 9

    expected_iterations = {
        (cpu, thread, iteration)
        for cpu in range(2)
        for thread in (cpu * 2 + 1, cpu * 2 + 2)
        for iteration in range(5)
    }

    command = [
        'qemu-system-aarch64',
        "-M", "virt,gic-version=3",
        "-cpu", "cortex-a72",
        "-smp", "2",
        "-nographic",
        "-kernel", str(KERNEL),
    ]

    observed = set()
    iterations = set()
    exited = set()
    deadline = time.monotonic() + 30

    with subprocess.Popen(
        command,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        bufsize=0,
    ) as qemu, selectors.DefaultSelector() as selector:
        selector.register(qemu.stdout, selectors.EVENT_READ)
        pending = bytearray()

        try:
            while time.monotonic() < deadline:
                if not selector.select(timeout=0.25):
                    continue

                chunk = qemu.stdout.read(4096)
                if not chunk:
                    raise RuntimeError(
                        "QEMU exited before the checks completed"
                    )

                pending.extend(chunk)

                while b"\n" in pending:
                    raw, _, rest = pending.partition(b"\n")
                    pending = bytearray(rest)

                    line = raw.decode(errors="replace").strip()
                    print(line, flush=True)

                    if "FAIL" in line or "Lych Kernel Exception" in line:
                        raise RuntimeError(line)

                    if line.startswith("Process 0x"):
                        if line not in required or line in observed:
                            raise RuntimeError("Unexpected process exit: " + line)

                    if line in required:
                        observed.add(line)

                    match = re.fullmatch(
                        r"CPU: (0x[0-9A-Fa-f]+) "
                        r"Thread: (0x[0-9A-Fa-f]+) "
                        r"Iteration: (0x[0-9A-Fa-f]+)",
                        line,
                    )

                    if match:
                        entry = tuple(
                            int(value, 16)
                            for value in match.groups()
                        )

                        if entry in iterations or entry not in expected_iterations:
                            raise RuntimeError(
                                "Unexpected thread iteration: " + line
                            )

                        iterations.add(entry)

                    match = re.fullmatch(
                        r"Thread exited: (0x[0-9A-Fa-f]+)",
                        line,
                    )

                    if match:
                        thread_id = int(match.group(1), 16)

                        if thread_id in exited:
                            raise RuntimeError(
                                "Duplicate thread exit: " + line
                            )

                        exited.add(thread_id)

                        if len(exited) > expected_exits:
                            raise RuntimeError(
                                "Unexpected extra thread exit"
                            )

                if (
                    required == observed
                    and iterations == expected_iterations
                    and len(exited) == expected_exits
                ):
                    print("QEMU boot regression passed")
                    return

            raise RuntimeError(
                f"Boot timed out. Missing markers: "
                f"{sorted(required - observed)}; "
                f"iterations: {len(iterations)}/20; "
                f"exits: {len(exited)}/{expected_exits}"
            )

        finally:
            qemu.terminate()

            try:
                qemu.wait(timeout=5)
            except subprocess.TimeoutExpired:
                qemu.kill()
                qemu.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--scheduler-check", action="store_true")
    args = parser.parse_args()

    test_boot_kernel(args.scheduler_check)