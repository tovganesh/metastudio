"""Compare the molecular tailoring approach (MTA) with full calculations at the same geometry.

Usage: python tools/mta-benchmark.py {trend,dft,speed,table} [output folder]

Run from the folder rust after `cargo build --release`, on mains power, with nothing else running.
It needs only Python. Each calculation is one run of `metastudio gradient`. Its record is kept in
the output folder, so a run that was stopped goes on where it was.

trend  HF/6-31G(d) for all molecules, in full and at 3, 4 and 5 Å
dft    B3LYP/6-31G(d) for three molecules, in full and at 4 Å, twice
speed  the large molecules at HF/6-31G(d) a second time, in full and at 4 Å
table  only the results so far
"""

import ctypes
import json
import math
import pathlib
import statistics
import subprocess
import sys
import time

RUST = pathlib.Path(__file__).resolve().parents[1]
MOLECULES = RUST.parent / "metastudio/benchmarks/molecules"
PROGRAM = RUST / "target/release" / ("metastudio" + (".exe" if sys.platform == "win32" else ""))
BASIS = "6-31G*"
# Smallest first, so that mistakes show early.
FILES = {
    "folic-acid": "optimized/folic-acid.xyz",
    "cholesterol": "optimized/cholesterol.xyz",
    "alpha-tocopherol": "optimized/alpha-tocopherol.xyz",
    "beta-carotene": "optimized/beta-carotene.xyz",
    "taxol": "optimized/taxol.xyz",
    "alpha-cyclodextrin": "optimized/alpha-cyclodextrin.xyz",
    "polyglycine-extended": "polyglycine-extended.xyz",
    "polyglycine-helix": "polyglycine-helix.xyz",
}
# Those with more than 1,000 basis functions.
LARGE = ["taxol", "alpha-cyclodextrin", "polyglycine-extended", "polyglycine-helix"]
WITH_DFT = ["alpha-tocopherol", "polyglycine-extended", "polyglycine-helix"]


def full_speed(process):
    """Windows may keep programs without a window on the slow cores. This asks it not to."""
    if sys.platform != "win32":
        return
    # Version 1; control the execution speed; and do not limit it.
    state = (ctypes.c_uint32 * 3)(1, 1, 0)
    handle = ctypes.c_void_p(int(process._handle))
    if not ctypes.windll.kernel32.SetProcessInformation(handle, 4, state, ctypes.sizeof(state)):
        sys.exit("Windows refused to run the program at full speed")


def awake():
    """Seconds, without those the computer slept."""
    if sys.platform != "win32":
        return time.monotonic()
    ticks = ctypes.c_uint64()
    ctypes.windll.kernel32.QueryUnbiasedInterruptTime(ctypes.byref(ticks))
    return ticks.value / 1e7


def on_battery():
    if sys.platform != "win32":
        return False
    status = (ctypes.c_byte * 12)()
    ctypes.windll.kernel32.GetSystemPowerStatus(status)
    return status[0] == 0


def run(command):
    """Runs the program at full speed. Returns its output and the seconds it took."""
    start = awake()
    with subprocess.Popen(
        [str(PROGRAM), *map(str, command)],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8",
    ) as process:  # fmt: skip
        full_speed(process)
        output = process.communicate()[0]
    if process.returncode:
        sys.exit(f"{command}\n{output}")
    return output, awake() - start


def calculate(folder, molecule, method, goodness, number):
    """Does one calculation, unless its record exists."""
    path = record_path(folder, molecule, method, goodness, number)
    if path.exists():
        return
    battery = on_battery()
    part = path.with_suffix(".part")
    mta = [] if goodness is None else ["--mta", goodness]
    file = MOLECULES / FILES[molecule]
    _, seconds = run(
        ["gradient", file, "--method", method, "--basis", BASIS, *mta, "--json", part]
    )
    record = json.loads(part.read_text(encoding="utf-8"))
    record["benchmark"] = {
        "seconds": seconds,
        "on_battery": battery or on_battery(),
        "finished": time.strftime("%Y-%m-%d %H:%M:%S"),
    }
    part.write_text(json.dumps(record), encoding="utf-8")
    part.replace(path)
    print(f"{path.stem}: {seconds:.1f} s, {record['energy']:.8f} hartree", flush=True)


def record_path(folder, molecule, method, goodness, number):
    kind = "full" if goodness is None else f"{goodness}A"
    return folder / f"{molecule}-{method}-{kind}-{number}.json"


def records(folder, molecule, method, goodness):
    paths = (record_path(folder, molecule, method, goodness, n) for n in (1, 2, 3))
    return [json.loads(p.read_text(encoding="utf-8")) for p in paths if p.exists()]


def seconds(runs):
    return statistics.median(r["benchmark"]["seconds"] for r in runs)


def table(folder):
    print("\nErrors against the full calculation: energy in millihartree, gradient in hartree/bohr.\n")
    print("| Molecule | Method | Asked, Å | Reached, Å | Fragments / terms | Largest | Energy error "
          "| Gradient, largest | Gradient, rms | Time, estimated | Time, measured |")  # fmt: skip
    print("|" + "---|" * 11)
    for method in ("hf", "b3lyp5"):
        for molecule in FILES:
            full = records(folder, molecule, method, None)
            for goodness in (3, 4, 5):
                runs = records(folder, molecule, method, goodness)
                if not (full and runs):
                    continue
                r = runs[0]
                errors = [
                    a - b
                    for p, q in zip(r["gradient"], full[0]["gradient"], strict=True)
                    for a, b in zip(p, q, strict=True)
                ]
                rms = math.sqrt(statistics.fmean(e * e for e in errors))
                reached = r["goodness_angstrom"]
                cells = [
                    molecule,
                    method,
                    goodness,
                    "all" if reached is None else f"{reached:.2f}",
                    f"{len(r['fragments'])} / {len(r['terms'])}",
                    max(map(len, r["fragments"])),
                    f"{1e3 * (r['energy'] - full[0]['energy']):.3f}",
                    f"{max(map(abs, errors)):.1e}",
                    f"{rms:.1e}",
                    f"{r['relative_cost']:.2f}",
                    f"{seconds(runs) / seconds(full):.2f}",
                ]
                print("| " + " | ".join(map(str, cells)) + " |")
    print("\nAll times in seconds, in the order they were run.\n")
    print("| Molecule | Method | Functions | In full | 3 Å | 4 Å | 5 Å |")
    print("|" + "---|" * 7)
    battery = 0
    for method in ("hf", "b3lyp5"):
        for molecule in FILES:
            runs = [records(folder, molecule, method, g) for g in (None, 3, 4, 5)]
            if not runs[0]:
                continue
            battery += sum(r["benchmark"]["on_battery"] for rs in runs for r in rs)
            times = [", ".join(f"{r['benchmark']['seconds']:.1f}" for r in rs) for rs in runs]
            print("| " + " | ".join([molecule, method, str(runs[0][0]["functions"]), *times]) + " |")
    print(f"\nRuns on battery: {battery}")


def main():
    if not 2 <= len(sys.argv) <= 3 or sys.argv[1] not in ("trend", "dft", "speed", "table"):
        sys.exit(__doc__)
    folder = pathlib.Path(sys.argv[2] if len(sys.argv) > 2 else RUST / "target/mta-benchmark")
    folder.mkdir(parents=True, exist_ok=True)
    if sys.argv[1] == "trend":
        for molecule in FILES:
            for goodness in (None, 4, 3, 5):
                calculate(folder, molecule, "hf", goodness, 1)
    elif sys.argv[1] == "dft":
        for molecule in WITH_DFT:
            for number in (1, 2):
                for goodness in (None, 4):
                    calculate(folder, molecule, "b3lyp5", goodness, number)
    elif sys.argv[1] == "speed":
        for molecule in LARGE:
            for number in (1, 2):
                for goodness in (None, 4):
                    calculate(folder, molecule, "hf", goodness, number)
    table(folder)


if __name__ == "__main__":
    main()
