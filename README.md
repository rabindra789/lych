<p align="center">
  <img src="assets/lych-logo.svg" alt="Lych OS" width="120">
</p>

<h1 align="center">Lych OS</h1>

<p align="center">An open-source ARM64 operating system written in Rust.</p>

<p align="center">
  <a href="#contributing"><strong>Contribute</strong></a> ·
  <a href="#sponsor-lych"><strong>Sponsor Lych</strong></a> ·
  <a href="https://lych-os.tech/">Website</a> ·
  <a href="https://docs.lych-os.tech/">Docs</a> ·
  <a href="https://github.com/rabindra789/lych/discussions">Discussions</a> ·
  <a href="#roadmap">Roadmap</a>
</p>

[![CI](https://github.com/rabindra789/lych/actions/workflows/ci.yml/badge.svg)](https://github.com/rabindra789/lych/actions/workflows/ci.yml)
[![License](https://img.shields.io/github/license/rabindra789/lych)](https://github.com/rabindra789/lych/blob/main/LICENSE)

Lych boots two Cortex-A72 CPUs on QEMU `virt`, schedules kernel threads on both, and runs its first userspace process. That process asks for its PID, writes to the serial console, and exits. You can follow the entire path from [ARM64 startup](arch/arm64/boot.S) to [the first userspace instructions](arch/arm64/user.S) and [the Rust syscall handler](kernel/src/syscall.rs).

New to kernel code? Start with [how the first program prints a line](https://docs.lych-os.tech/userspace). If you’re here for scheduling, [here’s the story of the six thread exits](https://docs.lych-os.tech/scheduler). We thought we were testing a wake during sleep. One missing flag meant the second CPU never sent it. The [regression test](kernel/src/sched/check.rs) now checks exactly when that wake arrives and what happens to it.

## Contributing

If you figured out something that took a while to click, a short explanation is a welcome first patch. Here are three ideas. [Check existing issues](https://github.com/rabindra789/lych/issues) for related work or [start a discussion](https://github.com/rabindra789/lych/discussions) to coordinate a larger change.

| Area | A first pull request | Start here |
| --- | --- | --- |
| Documentation | Add a worked example to the kernel notes tracing `getpid` all the way to `current_pid()` and back. | [User program](arch/arm64/user.S) · [Exception handler](kernel/src/arch/user.rs) |
| Python tooling | Make a boot timeout list the missing CPU, thread and iteration combinations alongside the counts. | [Boot regression](scripts/test_boot_kernel.py) |
| ARM64 and Rust | Add a userspace check that a write larger than one page returns `EINVAL`. | [Syscall implementation](kernel/src/syscall.rs) · [EL0 checks](arch/arm64/user.S) |

Fork the repository, make a focused change on a branch, and open a pull request describing the behavior and how you checked it. For kernel changes, include the relevant QEMU output. See the [contribution guide](CONTRIBUTING.md), [Code of Conduct](CODE_OF_CONDUCT.md) and [private security reporting instructions](SECURITY.md).

## Sponsor Lych

We’d like two programs to store different numbers at [the same virtual address](https://docs.lych-os.tech/memory) and each get its own number back after a context switch. Sponsorship would fund the time to make that work, test it and review patches. An ARM64 board with serial access or remote lab time would help us test beyond QEMU.

- [Sponsor development on Buy Me a Coffee](https://buymeacoffee.com/rabindra789)
- [Discuss company sponsorship or hardware support](mailto:rabindrameher116@gmail.com?subject=Lych%20OS%20sponsorship) with the maintainer. For hardware, please include the board model and available documentation.

## Current status

| Subsystem | What works on QEMU |
| --- | --- |
| [Boot and exceptions](kernel/src/arch/) | ARM64 assembly enters a `no_std` Rust kernel at EL1. Exception handlers report faults and return from breakpoints. The [PL011 UART](kernel/src/drivers/uart.rs) serializes output across CPUs. |
| [Memory](kernel/src/memory/) | A bitmap tracks physical frames. Four-level page tables map RAM, UART and user pages. The shared heap reuses and coalesces free blocks and grows on demand within a limit. |
| [Two-CPU scheduling](kernel/src/sched/) | PSCI starts CPU1. GICv3 delivers timer and inter-processor interrupts. Threads can yield, be preempted, block, wake across CPUs and sleep until a deadline. |
| [Userspace](kernel/src/process.rs) | One embedded user program runs at EL0 as PID 1. It exercises `getpid`, `write` and `exit`, survives a timer interrupt and verifies that a kernel read is denied. |
| [Address spaces](kernel/src/memory/address_space.rs) | A boot check builds two sets of page tables, verifies distinct physical stacks at the same virtual address and checks that the frames are released. Switching live processes between these tables is future work. |

## Getting started

Install [rustup](https://rustup.rs/) and QEMU with `qemu-system-aarch64`. On Debian or Ubuntu, install `qemu-system-arm` and optionally `gdb-multiarch` for debugging. [The toolchain file](rust-toolchain.toml) pins Rust and requests the ARM64 target, Rust sources and rustfmt.

```sh
git clone https://github.com/rabindra789/lych.git
cd lych
rustup show
./scripts/lych run
```

On Windows, use Git Bash or replace `./scripts/lych` with `.\scripts\lych.ps1` in PowerShell. Both launchers build the kernel and start QEMU with two CPUs by default. Press **Ctrl+A**, then **X** to quit QEMU.

| Command | Purpose |
| --- | --- |
| `./scripts/lych build` | Build the ELF at `target/aarch64-unknown-none/release/kernel`. |
| `./scripts/lych debug` | Start QEMU paused with a GDB stub on port 1234. |
| `./scripts/lych gdb` | Attach from a second terminal. |
| `./scripts/lych fmt` and `./scripts/lych fmt-check` | Format Rust or check formatting. |
| `./scripts/lych clean` | Remove build artifacts. |

For help reading the serial output, see the [build and debugging guide](https://docs.lych-os.tech/building).

### Run the regression checks

On Linux with Python 3 and QEMU, run the same checks as [CI](.github/workflows/ci.yml). Each boot test runs the binary from the preceding build.

```sh
cargo fmt --all --check
cargo build --release --locked
python3 scripts/test_boot_kernel.py
python3 scripts/test_reproducible_build.py
cargo build --release --locked --features scheduler-check
python3 scripts/test_boot_kernel.py --scheduler-check
```

The scheduler build must emit all three lines below, in any order, in addition to the normal boot and userspace checks.

```text
Scheduler check passed on CPU 0x0000000000000000
Scheduler check passed on CPU 0x0000000000000001
PASS: cross-CPU wake permit survived timed sleep
```

## Roadmap

The next milestone is to run more than one user process with private stacks. The phases below overlap as the kernel grows.

| Phase | Progress and remaining work |
| --- | --- |
| 1. Boot and exceptions | Implemented on QEMU `virt`. |
| 2. Memory | Frame allocation, paging and the kernel heap are in place. |
| 3. Time and interrupts | Per-CPU timer interrupts and timed sleep work. |
| 4. Processes | Kernel threads and the first user process run. Multiple user processes are next. |
| 5. Virtual memory | Private stack mappings are tested. Live address-space switching and copy-on-write remain ahead. |
| 6. Userspace | An embedded EL0 program makes system calls. ELF loading and standalone applications are planned. |
| 7. Drivers | Serial output works. Graphics, input, storage and filesystems are planned. |
| 8. Networking | Ethernet and TCP/IP are planned. |
| 9. Multiprocessor | Two CPUs run local schedulers with cross-CPU wakeups. Support for more CPUs is future work. |

QEMU `virt` is the current platform. Future targets include Raspberry Pi, other ARM64 boards, ARM laptops and phones. See the [development notes](docs/notes.md) for the design history and [GitHub Actions](https://github.com/rabindra789/lych/actions) for test results.

## License

Lych is available under the [MIT License](LICENSE).
