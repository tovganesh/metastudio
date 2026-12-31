"""Compute the reference values in rust/fixtures with PySCF. See README.md.

Usage: python make_fixtures.py {hf,dft,ri,hessian,frequencies,opt,grids,functionals,lebedev,timing,speed}...
"""

import json
import os
import pathlib
import platform
import statistics
import sys
import tempfile
import time
from concurrent.futures import ProcessPoolExecutor
from math import cos, pi, radians, sin, sqrt

import basis_set_exchange as bse
import numpy as np
import pyscf
from basis_set_exchange.writers import write_formatted_basis_str
from pyscf import dft, gto, hessian, lib, scf  # noqa: F401, hessian adds Hessian() to scf
from pyscf.data import elements, nist
from pyscf.dft import gen_grid, libxc
from pyscf.gto.basis import parse_nwchem
from pyscf.hessian import thermo
from scipy.linalg import expm

RUST = pathlib.Path(__file__).resolve().parents[2]
FIXTURES = RUST / "fixtures"
BASIS_DATA = RUST / "crates/meta-basis/data"
OPT_STARTS = RUST / "crates/meta-opt/tests/geometries"
BENCHMARKS = RUST.parent / "metastudio/benchmarks/molecules"
BOHR = 0.529177210903
PROCESSES = 4

FUNCTIONALS = {
    "svwn5": "lda,vwn",
    "pbe": "pbe",
    "b3lyp5": "b3lyp5",
    "b3lyp-rpa": "b3lypg",
    "pbe0": "pbe0",
}

# ---------------------------------------------------------------- molecules, in ångström


def linear(*atoms):
    return [(symbol, (0.0, 0.0, z)) for symbol, z in atoms]


def tetrahedral(center, r):
    a = r / sqrt(3)
    corners = [(a, a, a), (a, -a, -a), (-a, a, -a), (-a, -a, a)]
    return [(center, (0.0, 0.0, 0.0))] + [("H", corner) for corner in corners]


def pyramidal(center, r, angle):
    """XH3 from its bond length and H-X-H angle; 120 degrees is planar."""
    rho = 2 * r * sin(radians(angle) / 2) / sqrt(3)
    z = sqrt(max(r * r - rho * rho, 0.0))
    hydrogens = [(rho * cos(2 * pi * k / 3), rho * sin(2 * pi * k / 3), z) for k in range(3)]
    return [(center, (0.0, 0.0, 0.0))] + [("H", h) for h in hydrogens]


def ethane():
    x, rho = 0.7675 + 1.094 * cos(radians(68.8)), 1.094 * sin(radians(68.8))
    atoms = [("C", (-0.7675, 0.0, 0.0)), ("C", (0.7675, 0.0, 0.0))]
    for k in range(6):  # staggered
        side = 1 if k % 2 else -1
        atoms.append(("H", (side * x, rho * cos(pi * k / 3), rho * sin(pi * k / 3))))
    return atoms


def planar(pairs):
    return [(symbol, (x, y, 0.0)) for symbol, x, y in pairs]


# The geometries of the tables in the plan, in bohr and not rotated.
WATER = [
    ("O", (0.0, -0.143225816552, 0.0)),
    ("H", (1.638036840407, 1.136548822547, 0.0)),
    ("H", (-1.638036840407, 1.136548822547, 0.0)),
]
HYDROXYL = [("O", (0.0, 0.0, 0.0)), ("H", (0.0, 0.0, 1.8331))]


def rotated(atoms):
    """In bohr, turned so that no bond lies along an axis."""
    generator = np.array([[0, -0.4, 0.7], [0.4, 0, -0.5], [-0.7, 0.5, 0]])
    turn = expm(generator)
    return [(symbol, tuple(turn @ np.array(p) / BOHR)) for symbol, p in atoms]


# name, atoms in bohr, charge, multiplicity, basis set, Cartesian
C, S = True, False
# fmt: off
CASES = [
    ("H", rotated(linear(("H", 0))), 0, 2, "6-311++G**", S),
    ("He", rotated(linear(("He", 0))), 0, 1, "cc-pVTZ", S),
    ("H2", rotated(linear(("H", 0), ("H", 0.741))), 0, 1, "def2-TZVP", S),
    ("H2+", rotated(linear(("H", 0), ("H", 1.06))), 1, 2, "6-31G**", C),
    ("Li", rotated(linear(("Li", 0))), 0, 2, "6-31+G*", C),
    ("LiH", rotated(linear(("Li", 0), ("H", 1.596))), 0, 1, "6-311G*", S),
    ("N2", rotated(linear(("N", 0), ("N", 1.098))), 0, 1, "cc-pVTZ", S),
    ("O2", rotated(linear(("O", 0), ("O", 1.208))), 0, 3, "6-31G*", C),
    ("F2", rotated(linear(("F", 0), ("F", 1.412))), 0, 1, "def2-SVP", S),
    ("HF", rotated(linear(("F", 0), ("H", 0.917))), 0, 1, "6-31++G**", C),
    ("HCl", rotated(linear(("Cl", 0), ("H", 1.275))), 0, 1, "6-311G**", S),
    ("CO", rotated(linear(("C", 0), ("O", 1.128))), 0, 1, "cc-pVDZ", S),
    ("CO2", rotated(linear(("O", -1.16), ("C", 0), ("O", 1.16))), 0, 1, "6-31G", C),
    ("H2O", WATER, 0, 1, "6-31G*", C),
    ("H2S", rotated(planar([("S", 0, 0), ("H", 0.9617, 0.9274), ("H", -0.9617, 0.9274)])),
     0, 1, "def2-TZVP", S),
    ("NH3", rotated(pyramidal("N", 1.012, 106.7)), 0, 1, "6-311++G**", S),
    ("PH3", rotated(pyramidal("P", 1.420, 93.3)), 0, 1, "6-31G**", C),
    ("CH4", rotated(tetrahedral("C", 1.087)), 0, 1, "6-311G", S),
    ("SiH4", rotated(tetrahedral("Si", 1.480)), 0, 1, "3-21G", C),
    ("C2H2", rotated(linear(("H", -1.6645), ("C", -0.6015), ("C", 0.6015), ("H", 1.6645))),
     0, 1, "cc-pVDZ", S),
    ("C2H4", rotated(planar([("C", -0.6695, 0), ("C", 0.6695, 0), ("H", -1.2321, 0.9289),
     ("H", -1.2321, -0.9289), ("H", 1.2321, 0.9289), ("H", 1.2321, -0.9289)])),
     0, 1, "6-31G*", C),
    ("C2H6", rotated(ethane()), 0, 1, "STO-3G", S),
    ("CH3OH", rotated([("C", (0, 0, 0)), ("O", (1.427, 0, 0)), ("H", (1.7367, 0.9045, 0)),
     ("H", (-0.3649, -1.0303, 0)), ("H", (-0.3649, 0.5151, 0.8923)),
     ("H", (-0.3649, 0.5151, -0.8923))]), 0, 1, "6-31+G*", C),
    ("H2CO", rotated(planar([("C", 0, 0), ("O", 1.205, 0), ("H", -0.5871, 0.9432),
     ("H", -0.5871, -0.9432)])), 0, 1, "6-311G**", S),
    ("HCN", rotated(linear(("H", -1.065), ("C", 0), ("N", 1.153))), 0, 1, "6-311G*", S),
    ("OH", HYDROXYL, 0, 2, "6-31G*", C),
    ("CH3", rotated(pyramidal("C", 1.079, 120)), 0, 2, "def2-SVP", S),
    ("NO", rotated(linear(("N", 0), ("O", 1.151))), 0, 2, "6-311G", S),
    ("NH4+", rotated(tetrahedral("N", 1.02)), 1, 1, "6-31G", C),
    ("OH-", rotated(linear(("O", 0), ("H", 0.964))), -1, 1, "6-31++G**", C),
    # Extra to the 30: the rows of the plan's table, diffuse functions, and heavy elements.
    ("H2O", WATER, 0, 1, "STO-3G", S),
    ("H2O", WATER, 0, 1, "6-31G*", S),
    ("H2O", WATER, 0, 1, "cc-pVTZ", S),
    ("H2O", WATER, 0, 1, "def2-TZVP", S),
    ("H2O", WATER, 0, 1, "6-31++G**", C),
    ("K", rotated(linear(("K", 0))), 0, 2, "6-31G*", C),
    ("Fe2+", rotated(linear(("Fe", 0))), 2, 5, "3-21G", C),
    ("HBr", rotated(linear(("Br", 0), ("H", 1.414))), 0, 1, "cc-pVTZ", S),
]
# fmt: on
DFT_CASES = ["H2O", "OH", "N2", "O2", "HF", "HCl", "CH4", "H2CO", "C2H4", "CH3"]

# From the plan: energy, then one gradient element as (atom, axis, value).
HF_TABLE = {
    ("H2O", "STO-3G", S): (-74.9420799540, (0, 1, -0.09744138)),
    ("H2O", "6-31G*", C): (-75.9747482612, (0, 1, -0.12337522)),
    ("H2O", "6-31G*", S): (-75.9736804699, (0, 1, -0.12252540)),
    ("H2O", "cc-pVTZ", S): (-76.0179218512, (0, 1, -0.13080050)),
    ("H2O", "def2-TZVP", S): (-76.0205776849, (0, 1, -0.13081203)),
    ("OH", "6-31G*", C): (-75.3821418719, (1, 2, 0.01204246)),
}
WATER_DFT_TABLE = {
    "svwn5": -75.8246640011,
    "pbe": -76.3025386209,
    "b3lyp5": -76.3486224275,
    "b3lyp-rpa": -76.3856338728,
    "pbe0": -76.3001127710,
}
HYDROXYL_B3LYP5 = -75.6899656517

# ---------------------------------------------------------------- calculations


def basis_for(name, symbols):
    """The numbers in meta-basis/data, so that both programs use the same ones."""
    file = name.lower().replace("*", "s").replace("+", "p") + ".json"
    data = json.loads((BASIS_DATA / file).read_text(encoding="utf-8"))
    wanted = {str(gto.charge(s)) for s in symbols}
    data["elements"] = {z: e for z, e in data["elements"].items() if z in wanted}
    text = write_formatted_basis_str(data, "nwchem")
    return {s: parse_nwchem.parse(text, s) for s in set(symbols)}


def molecule(case):
    _, atoms, charge, multiplicity, basis, cartesian = case
    return gto.M(
        atom=atoms,
        unit="Bohr",
        basis=basis_for(basis, [s for s, _ in atoms]),
        cart=cartesian,
        charge=charge,
        spin=multiplicity - 1,
        verbose=0,
    )


def converge(method, density):
    """The nearest stable solution, following instabilities downhill."""
    method.conv_tol, method.conv_tol_grad, method.max_cycle = 1e-12, 1e-8, 60
    for _ in range(10):
        method.kernel(density)
        if not method.converged:
            # Fe2+: turning the open d shell costs no energy, so 1e-8 is out of reach.
            # The energy error is of the order of the gradient squared.
            second_order = method.newton()
            second_order.conv_tol, second_order.conv_tol_grad = 1e-11, 1e-6
            second_order.kernel(method.mo_coeff, method.mo_occ)
            method.mo_coeff, method.mo_occ = second_order.mo_coeff, second_order.mo_occ
            method.mo_energy, method.e_tot = second_order.mo_energy, second_order.e_tot
            method.converged = second_order.converged
        if not method.converged:
            return None
        if method.mol.nelectron == 1:
            return method  # nothing to rotate against
        orbitals, _, stable, _ = method.stability(return_status=True)
        if stable:
            return method
        density = method.make_rdm1(orbitals, method.mo_occ)
    return None


def solve(make, open_shell):
    """The lowest stable solution from several starts."""
    method = make()
    starts = [method.get_init_guess(key=key) for key in ("minao", "atom", "1e")]
    found = [m for m in (converge(make(), d) for d in starts) if m is not None]
    if open_shell and found:
        rng = np.random.default_rng(1)
        best = min(found, key=lambda m: m.e_tot)
        n = best.mo_coeff[0].shape[1]
        for _ in range(5):
            turned = []
            for c in best.mo_coeff:
                a = rng.normal(scale=0.3, size=(n, n)) / sqrt(n)
                turned.append(c @ expm(a - a.T))
            trial = converge(make(), best.make_rdm1(np.array(turned), best.mo_occ))
            if trial is not None:
                found.append(trial)
    if not found:
        raise RuntimeError("no start converged")
    energies = sorted({round(float(m.e_tot), 8) for m in found})
    return min(found, key=lambda m: m.e_tot), energies


def describe(case, mol):
    name, atoms, charge, multiplicity, basis, cartesian = case
    return {
        "name": name,
        "symbols": [s for s, _ in atoms],
        "positions": [[round(float(x), 12) for x in p] for _, p in atoms],
        "charge": charge,
        "multiplicity": multiplicity,
        "basis": basis,
        "kind": "cartesian" if cartesian else "spherical",
        "functions": int(mol.nao),
        "electrons": [int(n) for n in mol.nelec],
        "nuclear_repulsion": round(float(mol.energy_nuc()), 12),
    }


def rounded(gradient):
    return [[round(float(x), 10) + 0.0 for x in row] for row in gradient]


def hf_case(case):
    lib.num_threads(2)
    # Round the geometry first, so that the file holds exactly what was computed.
    case = (case[0], [(s, tuple(round(float(x), 12) for x in p)) for s, p in case[1]], *case[2:])
    mol = molecule(case)
    open_shell = mol.spin != 0
    solution, energies = solve(lambda: (scf.UHF if open_shell else scf.RHF)(mol), open_shell)
    gradient = solution.nuc_grad_method().kernel()
    row = describe(case, mol) | {
        "reference": "unrestricted" if open_shell else "restricted",
        "energy": round(float(solution.e_tot), 11),
        "s_squared": round(float(solution.spin_square()[0]), 9) + 0.0 if open_shell else 0.0,
        "gradient": rounded(gradient),
    }
    expected = HF_TABLE.get((case[0], case[4], case[5]))
    if expected:
        energy, (atom, axis, slope) = expected
        assert abs(row["energy"] - energy) < 1e-9, (row, energy)
        assert abs(row["gradient"][atom][axis] - slope) < 1e-7, (row, slope)
        print("matches the plan's table:", case[0], case[4], row["kind"], flush=True)
    print(f"{case[0]:6} {case[4]:11} {row['energy']:.10f}  stable solutions {energies}", flush=True)
    return row


def kohn_sham(mol, functional, atom_grid):
    method = (dft.UKS if mol.spin else dft.RKS)(mol, xc=FUNCTIONALS[functional])
    method.conv_tol, method.conv_tol_grad, method.max_cycle = 1e-12, 1e-7, 200
    method.grids.atom_grid = atom_grid
    method.grids.prune = None
    method.small_rho_cutoff = 0
    return method


def dft_case(job):
    case, functional = job
    lib.num_threads(2)
    case = (case[0], [(s, tuple(round(float(x), 12) for x in p)) for s, p in case[1]], *case[2:])
    mol = molecule(case)
    method = kohn_sham(mol, functional, (99, 590))
    method.kernel()
    assert method.converged, job
    gradient = method.nuc_grad_method()
    gradient.grid_response = True
    row = describe(case, mol) | {
        "reference": "unrestricted" if mol.spin else "restricted",
        "functional": functional,
        "energy": round(float(method.e_tot), 11),
        "gradient": rounded(gradient.kernel()),
    }
    print(f"{case[0]:6} {functional:10} {row['energy']:.10f}", flush=True)
    return row


# ---------------------------------------------------------------- files


def write(name, content):
    """One case or number list per line: small files with readable diffs."""
    about = {"pyscf": pyscf.__version__, "libxc": libxc.__version__} | content.pop("about", {})
    lines = [f'"about": {json.dumps(about, ensure_ascii=False)}']
    for key, value in content.items():
        if isinstance(value, list) and value and isinstance(value[0], (dict, list)):
            rows = ",\n".join(json.dumps(v, separators=(",", ":")) for v in value)
            lines.append(f'"{key}": [\n{rows}\n]')
        else:
            lines.append(f'"{key}": {json.dumps(value)}')
    FIXTURES.mkdir(exist_ok=True)
    text = "{\n" + ",\n".join(lines) + "\n}\n"
    json.loads(text)
    (FIXTURES / name).write_text(text, encoding="utf-8", newline="\n")
    print("wrote", name, len(text), "bytes", flush=True)


UNITS = "bohr, hartree, hartree per bohr"


def make_hf():
    with ProcessPoolExecutor(PROCESSES) as pool:
        cases = list(pool.map(hf_case, CASES))
    note = "lowest stable solution from several starting guesses"
    write("hf.json", {"about": {"units": UNITS, "solutions": note}, "cases": cases})


def make_dft():
    chosen = [next(c for c in CASES if c[0] == name) for name in DFT_CASES]
    jobs = [(case, functional) for case in chosen for functional in FUNCTIONALS]
    with ProcessPoolExecutor(PROCESSES) as pool:
        cases = list(pool.map(dft_case, jobs))
    note = "99 radial, 590 angular, not pruned; gradient includes grid response"
    write("dft.json", {"about": {"units": UNITS, "grid": note}, "cases": cases})


# name, functional, basis set, Cartesian
RI_CASES = [
    ("H2O", "pbe", "def2-SVP", S),
    ("C2H6", "pbe", "def2-SVP", S),
    ("H2O", "pbe", "6-31G*", C),
    ("OH", "b3lyp5", "6-31G*", C),
]


def ri_case(job):
    """Coulomb by density fitting, exchange exact."""
    name, functional, basis, cartesian = job
    lib.num_threads(2)
    _, atoms, charge, multiplicity, _, _ = next(c for c in CASES if c[0] == name)
    atoms = [(s, tuple(round(float(x), 12) for x in p)) for s, p in atoms]
    case = (name, atoms, charge, multiplicity, basis, cartesian)
    mol = molecule(case)
    exact = kohn_sham(mol, functional, (99, 590))
    exact.kernel()
    fitting = basis_for("def2-universal-jfit", [s for s, _ in atoms])
    fitted = kohn_sham(mol, functional, (99, 590)).density_fit(auxbasis=fitting, only_dfj=True)
    fitted.kernel()
    assert exact.converged and fitted.converged, job
    row = describe(case, mol) | {
        "reference": "unrestricted" if mol.spin else "restricted",
        "functional": functional,
        "energy": round(float(fitted.e_tot), 11),
        "exact_coulomb_energy": round(float(exact.e_tot), 11),
        "gradient": [],
    }
    difference = row["energy"] - row["exact_coulomb_energy"]
    print(f"{name:6} {functional:10} {row['energy']:.10f} {difference:.3e}", flush=True)
    return row


def make_ri():
    with ProcessPoolExecutor(PROCESSES) as pool:
        cases = list(pool.map(ri_case, RI_CASES))
    note = "Coulomb fitted with def2-universal-jfit; 99 radial, 590 angular, not pruned"
    write("ri.json", {"about": {"units": UNITS, "method": note}, "cases": cases})


# ---------------------------------------------------------------- geometry optimizations

def make_hessian():
    """Analytic second derivatives, checked with differences of gradients."""
    atoms = [(s, tuple(round(float(x), 12) for x in p)) for s, p in WATER]
    case = ("water", atoms, 0, 1, "6-31G*", True)

    def solved(atoms):
        method = scf.RHF(molecule((case[0], atoms, *case[2:])))
        method.conv_tol, method.conv_tol_grad = 1e-13, 1e-9
        method.kernel()
        assert method.converged
        return method

    method = solved(atoms)
    n = 3 * len(atoms)
    matrix = method.Hessian().kernel().transpose(0, 2, 1, 3).reshape(n, n)
    step = 1e-3
    for k in range(n):
        slopes = []
        for by in (step, -step):
            moved = [(s, [*p]) for s, p in atoms]
            moved[k // 3][1][k % 3] += by
            slopes.append(solved(moved).nuc_grad_method().kernel().ravel())
        assert abs((slopes[0] - slopes[1]) / (2 * step) - matrix[k]).max() < 1e-5
    row = describe(case, method.mol) | {
        "energy": round(float(method.e_tot), 11),
        "hessian": rounded(matrix),
    }
    note = "analytic, RHF; rows and columns are x, y, z of each atom in turn"
    write("hessian.json", {"about": {"units": UNITS + "^2", "hessian": note}, "cases": [row]})


def stationary(name, atoms, basis):
    """The nearest geometry without forces, by Newton steps. It can be a saddle point."""
    symbols = [s for s, _ in atoms]
    x = np.array([p for _, p in atoms], dtype=float) / BOHR
    for _ in range(50):
        x = x.round(12)
        case = (name, [(s, tuple(p)) for s, p in zip(symbols, x)], 0, 1, basis, True)
        method = scf.RHF(molecule(case))
        method.conv_tol, method.conv_tol_grad = 1e-13, 1e-9
        method.kernel()
        assert method.converged
        slope = method.nuc_grad_method().kernel()
        n = x.size
        matrix = method.Hessian().kernel().transpose(0, 2, 1, 3).reshape(n, n)
        if abs(slope).max() < 1e-7:
            return case, method, matrix
        # Without translations and rotations, for which the matrix has almost no curvature.
        step = -np.linalg.pinv(matrix, rcond=1e-3, hermitian=True) @ slope.ravel()
        x = x + step.reshape(-1, 3) * min(1, 0.2 / abs(step).max())
    raise RuntimeError(name)


def make_frequencies():
    """Harmonic wavenumbers with the masses of the most common isotopes, imaginary ones negative."""
    molecules = [
        ("water", [("O", (0, 0, 0)), ("H", (0.95, 0, 0)), ("H", (-0.24, 0.92, 0))], "6-31G*"),
        ("carbon-dioxide", linear(("C", 0), ("O", 1.14), ("O", -1.14)), "6-31G*"),
        (
            "formaldehyde",
            [("C", (0, 0, 0)), ("O", (0, 0, 1.18)), ("H", (0, 0.93, -0.58)), ("H", (0, -0.93, -0.58))],
            "6-31G*",
        ),
        (
            "flat-urea",
            [
                ("C", (0, 0, 0.14)), ("O", (0, 0, 1.36)),
                ("N", (0, 1.16, -0.61)), ("N", (0, -1.16, -0.61)),
                ("H", (0, 2.02, -0.10)), ("H", (0, -2.02, -0.10)),
                ("H", (0, 1.15, -1.61)), ("H", (0, -1.15, -1.61)),
            ],
            "STO-3G",
        ),
    ]  # fmt: skip
    rows = []
    for name, atoms, basis in molecules:
        case, method, matrix = stationary(name, atoms, basis)
        n = len(atoms)
        masses = np.array([elements.COMMON_ISOTOPE_MASSES[gto.charge(s)] for s, _ in atoms])
        blocks = matrix.reshape(n, 3, n, 3).transpose(0, 2, 1, 3)
        found = thermo.harmonic_analysis(method.mol, blocks, mass=masses)["freq_wavenumber"]
        found = sorted(float(np.real(w) - np.imag(w)) for w in np.asarray(found, dtype=complex))
        print(name, [round(w, 2) for w in found], flush=True)
        rows.append(
            describe(case, method.mol)
            | {
                "energy": round(float(method.e_tot), 11),
                "masses": masses.tolist(),
                "hessian": rounded(matrix),
                "wavenumbers": [round(w, 4) for w in found],
            }
        )
    note = "cm^-1, imaginary ones negative; masses of the most common isotopes in dalton"
    write("frequencies.json", {"about": {"units": UNITS + "^2", "wavenumbers": note}, "cases": rows})


# The limits of meta-opt: largest and RMS gradient, largest and RMS step, in atomic units.
OPT_LIMITS = (4.5e-4, 3e-4, 1.8e-3, 1.2e-3)
# Every coordinate of a start is moved by up to this, in ångström, so that symmetry cannot hold a
# molecule where the energy is not lowest.
NUDGE = 0.05
# Molecules whose start needs another seed than their place in the list.
OPT_SEEDS = {}


def shifted(atoms, x, y, z):
    return [(s, (a + x, b + y, c + z)) for s, (a, b, c) in atoms]


def opt_molecules():
    """Name, source, atoms in ångström, charge, multiplicity."""
    molecules = []
    for path in sorted(OPT_STARTS.glob("*.xyz")):
        _, title, *lines = path.read_text(encoding="utf-8").splitlines()
        rows = [line.split() for line in lines]
        atoms = [(s, tuple(float(v) for v in xyz)) for s, *xyz in rows]
        molecules.append((path.stem, title.split(", ")[1], atoms, 0, 1))
    water = [("O", (0.0, 0.0, 0.0)), ("H", (0.96, 0.0, 0.0)), ("H", (-0.24, 0.93, 0.0))]
    dioxide = [("O", (-1.16, 0.0, 0.0)), ("C", (0.0, 0.0, 0.0)), ("O", (1.16, 0.0, 0.0))]
    other = [("O", (0.0, 0.0, 0.0)), ("H", (0.7, 0.5, 0.45)), ("H", (-0.6, 0.6, 0.45))]
    ring = [
        (s, (1.7 * cos(t) + x, 1.7 * sin(t) + y, z))
        for t in (0.0, 2 * pi / 3, 4 * pi / 3)
        for s, (x, y, z) in [
            ("O", (0.0, 0.0, 0.0)),
            ("H", (0.96 * cos(t + 2.5), 0.96 * sin(t + 2.5), 0.0)),
            ("H", (0.5 * cos(t), 0.5 * sin(t), 0.8 if t else -0.8)),
        ]
    ]
    written = [
        ("water-dimer", water + shifted(other, 2.95, 0.1, 0.0), 0, 1),
        ("water-trimer", ring, 0, 1),
        ("hf-dimer", planar([("F", 0, 0), ("H", 0.92, 0), ("F", 2.9, 0.3), ("H", 3.3, 1.1)]), 0, 1),
        ("co2-water", dioxide + shifted(other, 0.2, 2.9, 0.0), 0, 1),
        ("neon-water", [("Ne", (0.0, 0.0, 3.2))] + water, 0, 1),
        ("hydronium", pyramidal("O", 1.0, 116), 1, 1),
        ("methyl", pyramidal("C", 1.1, 112), 0, 2),
        ("bent-hcn", planar([("H", 1.0, 0.5), ("C", 0, 0), ("N", -1.15, 0.1)]), 0, 1),
    ]
    return molecules + [(name, "written by hand", *rest) for name, *rest in written]


def opt_case(job):
    """An optimization with geomeTRIC, with energies from PySCF."""
    import geometric.engine
    import geometric.molecule
    import geometric.optimize

    seed, (name, source, atoms, charge, multiplicity) = job
    lib.num_threads(1)
    symbols = [s for s, _ in atoms]
    x = np.array([p for _, p in atoms])
    x += np.random.default_rng(OPT_SEEDS.get(name, seed)).uniform(-NUDGE, NUDGE, x.shape)
    start = np.round(x / BOHR, 10)

    def calculation(x, density=None):
        mol = molecule((name, list(zip(symbols, x)), charge, multiplicity, "6-31G*", True))
        method = (scf.UHF if mol.spin else scf.RHF)(mol)
        method.conv_tol = 1e-10
        method.kernel(density)
        assert method.converged, name
        return method

    energies = []

    class Engine(geometric.engine.Engine):
        density = None

        def calc_new(self, coords, dirname):
            method = calculation(coords.reshape(-1, 3), self.density)
            self.density = method.make_rdm1()
            energies.append(method.e_tot)
            return {"energy": method.e_tot, "gradient": method.nuc_grad_method().kernel().ravel()}

    shape = geometric.molecule.Molecule()
    shape.elem, shape.xyzs = symbols, [start * BOHR]
    gmax, grms, dmax, drms = OPT_LIMITS
    with tempfile.TemporaryDirectory() as folder:
        progress = geometric.optimize.run_optimizer(
            customengine=Engine(shape),
            input=folder + "/in",
            prefix=folder + "/out",
            convergence_energy=1.0,  # no limit
            convergence_gmax=gmax,
            convergence_grms=grms,
            convergence_dmax=dmax * BOHR,
            convergence_drms=drms * BOHR,
            maxiter=200,
        )
    final = progress.xyzs[-1] / BOHR
    method = calculation(final)
    n = len(symbols)
    hessian = method.Hessian().kernel().transpose(0, 2, 1, 3).reshape(3 * n, 3 * n)
    centered = final - final.mean(axis=0)
    motions = [np.tile(e, n) for e in np.eye(3)]
    motions += [np.cross(e, centered).ravel() for e in np.eye(3)]
    u, size, _ = np.linalg.svd(np.array(motions).T, full_matrices=False)
    u = u[:, size > 1e-2 * size[0]]
    inner = np.eye(3 * n) - u @ u.T
    # The rigid motions are moved out of the way.
    lowest = np.linalg.eigvalsh(inner @ hessian @ inner + 10 * u @ u.T)[0]
    row = {
        "name": name,
        "source": source,
        "symbols": symbols,
        "charge": charge,
        "multiplicity": multiplicity,
        "start": [[float(v) for v in p] for p in start],
        "final": [[round(float(v), 8) for v in p] for p in final],
        "evaluations": len(energies),
        "energy": round(float(method.e_tot), 9),
        "lowest_curvature": round(float(lowest), 6),
    }
    print(f"{name:18} {len(energies):3} {row['energy']:.8f} {lowest:.1e}", flush=True)
    return row


def make_opt():
    import geometric

    molecules = opt_molecules()
    assert len(molecules) == 36
    jobs = sorted(enumerate(molecules), key=lambda job: -len(job[1][2]))
    with ProcessPoolExecutor(os.cpu_count() * 2 // 3) as pool:
        rows = {row["name"]: row for row in pool.map(opt_case, jobs)}
    for row in rows.values():
        assert row["lowest_curvature"] > -1e-4, ("not a minimum; change its seed", row["name"])
    about = {
        "geometric": geometric.__version__,
        "units": UNITS + ", hartree per square bohr",
        "method": "HF/6-31G* with Cartesian functions",
        "limits": OPT_LIMITS,
        "starts": f"moved at random by up to {NUDGE} angstrom",
    }
    write("opt.json", {"about": about, "cases": [rows[m[0]] for m in molecules]})


def make_grids():
    """Stores each grid, after checking that the stored form keeps the energies."""
    for name, atoms, multiplicity, table in [
        ("grid_water.json", WATER, 1, WATER_DFT_TABLE),
        ("grid_oh.json", HYDROXYL, 2, {"b3lyp5": HYDROXYL_B3LYP5}),
    ]:
        mol = molecule((name, atoms, 0, multiplicity, "6-31G*", True))
        grid = dft.gen_grid.Grids(mol)
        grid.atom_grid, grid.prune = (75, 302), None
        per_atom = grid.gen_atomic_grids(mol)
        counts = [len(per_atom[s][1]) for s, _ in atoms]
        # Unsorted, so that points stay grouped by atom.
        # The three settings must be passed: the defaults skip the atomic size adjustment.
        points, weights = grid.get_partition(
            mol, per_atom, grid.radii_adjust, grid.atomic_radii, grid.becke_scheme
        )
        owner = np.repeat(np.arange(len(atoms)), counts)
        keep = np.abs(weights) > 1e-16
        rows = [
            [float(f"{x:.13g}") for x in (*p, w)] + [int(o)]
            for p, w, o in zip(points[keep], weights[keep], owner[keep])
        ]
        stored = np.array(rows)
        energies = {}
        for functional, expected in table.items():
            method = kohn_sham(mol, functional, (75, 302))
            method.grids.coords, method.grids.weights = stored[:, :3], stored[:, 3]
            energies[functional] = round(float(method.kernel()), 10)
            print(name, functional, energies[functional], "plan", expected, flush=True)
            assert method.converged and abs(energies[functional] - expected) < 1e-9
        about = {
            "grid": "75 radial, 302 angular, not pruned; weights below 1e-16 left out",
            "partition": "Becke, with Treutler-Ahlrichs size adjustment of Bragg radii",
            "columns": "x, y, z, weight, atom",
            "points before removal": len(weights),
        }
        write(name, {"about": about, "energies": energies, "points": rows})


def make_functionals():
    """Energy per electron and first derivatives, without exact exchange."""
    rng = np.random.default_rng(20261225)
    n = 60
    total = 10 ** rng.uniform(-6, 2, n)
    total[0] = 0.3
    zeta = rng.uniform(-0.99, 0.99, n)
    up, down = total * (1 + zeta) / 2, total * (1 - zeta) / 2

    def gradient(density):
        """Random direction, reduced gradient up to 3."""
        s = rng.uniform(0, 3, n)
        size = s * 2 * (3 * pi**2) ** (1 / 3) * density ** (4 / 3)
        direction = rng.normal(size=(3, n))
        return size * direction / np.linalg.norm(direction, axis=0)

    g_total, g_up, g_down = gradient(total), gradient(up), gradient(down)
    g_total[:, 0] = (0.1, 0.05, 0.02)
    dot = lambda a, b: np.sum(a * b, axis=0)
    result = {
        "about": {"energy": "per electron", "sigma": "products of density gradients"},
        "unpolarized": {"rho": total.tolist(), "sigma": dot(g_total, g_total).tolist()},
        "polarized": {
            "rho": [up.tolist(), down.tolist()],
            "sigma": [dot(a, b).tolist() for a, b in [(g_up, g_up), (g_up, g_down), (g_down, g_down)]],
        },
    }
    for name, code in FUNCTIONALS.items():
        gga = name != "svwn5"
        closed = np.vstack([total, g_total]) if gga else total
        opened = (np.vstack([up, g_up]), np.vstack([down, g_down])) if gga else (up, down)
        for key, rho, spin in [("unpolarized", closed, 0), ("polarized", opened, 1)]:
            energy, first = libxc.eval_xc(code, rho, spin=spin, deriv=1)[:2]
            entry = {"energy": energy.tolist(), "v_rho": np.asarray(first[0]).T.tolist()}
            if gga:
                entry["v_sigma"] = np.asarray(first[1]).T.tolist()
            assert np.all(np.isfinite(energy))
            result[key][name] = entry
    expected = {
        "svwn5": -0.556226330532,
        "pbe": -0.555966709687,
        "b3lyp5": -0.440980477981,
        "b3lyp-rpa": -0.444675743831,
    }
    for name, value in expected.items():
        assert abs(result["unpolarized"][name]["energy"][0] - value) < 1e-11, name
    write("functionals.json", result)


def make_lebedev():
    rules = []
    for points, degree in [(14, 5), (50, 11), (302, 29), (590, 41)]:
        rule = gen_grid.MakeAngularGrid(points)
        for k in range(degree // 2 + 1):
            for axis in range(3):
                moment = np.sum(rule[:, 3] * rule[:, axis] ** (2 * k))
                assert abs(moment - 1 / (2 * k + 1)) < 1e-13, (points, k)
        rules.append({"degree": degree, "points": rule.tolist()})
    write("lebedev.json", {"about": {"columns": "x, y, z, weight; weights sum to 1"}, "rules": rules})


def time_tocopherol(tolerance=None):
    """Times Fock builds and a whole SCF; returns the finished calculation and the figures."""
    lines = (BENCHMARKS / "alpha-tocopherol.sdf").read_text().splitlines()
    rows = [line.split() for line in lines[4 : 4 + int(lines[3][:3])]]
    atoms = [(r[3], tuple(float(x) / BOHR for x in r[:3])) for r in rows]
    mol = molecule(("alpha-tocopherol", atoms, 0, 1, "6-31G*", True))
    method = scf.RHF(mol).set(conv_tol=1e-8, direct_scf=True, max_memory=2000)
    if tolerance:
        method.direct_scf_tol = tolerance
    method._eri = None
    start = time.perf_counter()
    energy = method.kernel()
    scf_seconds = time.perf_counter() - start
    assert method.converged
    print("SCF", round(scf_seconds, 1), "s", file=sys.stderr, flush=True)
    # With the final density; that of separate atoms would leave out most of the work.
    builds = []
    density = method.make_rdm1()
    for _ in range(3):
        start = time.perf_counter()
        method.get_jk(mol, density)
        builds.append(round(time.perf_counter() - start, 2))
        print("full build", builds[-1], "s", file=sys.stderr, flush=True)
    return method, {
        "functions": int(mol.nao),
        "threads": lib.num_threads(),
        "energy": round(float(energy), 8),
        "cycles": int(method.cycles),
        "full_build_seconds": builds,
        "full_build_median_seconds": statistics.median(builds),
        "scf_seconds": round(scf_seconds, 1),
    }


def make_timing():
    method, figures = time_tocopherol()
    start = time.perf_counter()
    method.nuc_grad_method().kernel()
    gradient_seconds = time.perf_counter() - start
    content = {
        "about": {
            "machine": os.environ.get("MACHINE", platform.processor() or platform.machine()),
            "system": platform.platform(),
            "note": "one run, for orientation; the speed gate measures both programs side by side",
        },
        "molecule": "alpha-tocopherol.sdf",
        "method": "RHF/6-31G*, Cartesian, integrals recomputed each time",
        **figures,
        "gradient_seconds": round(gradient_seconds, 1),
    }
    write("timing.json", content)


def print_speed():
    """One line for speed.sh; writes no file. TOLERANCE replaces PySCF's screening threshold."""
    tolerance = float(os.environ.get("TOLERANCE", 0))
    method, figures = time_tocopherol(tolerance)
    start = time.perf_counter()
    gradient = method.nuc_grad_method().kernel()
    row = {
        "program": "pyscf",
        "threshold": method.direct_scf_tol,
        **figures,
        "gradient_seconds": round(time.perf_counter() - start, 1),
        "gradient_norm": round(float((gradient**2).sum() ** 0.5), 8),
    }
    print(json.dumps(row), flush=True)


COMMANDS = {
    "hf": make_hf,
    "dft": make_dft,
    "ri": make_ri,
    "hessian": make_hessian,
    "frequencies": make_frequencies,
    "opt": make_opt,
    "grids": make_grids,
    "functionals": make_functionals,
    "lebedev": make_lebedev,
    "timing": make_timing,
    "speed": print_speed,
}

if __name__ == "__main__":
    if not sys.argv[1:] or set(sys.argv[1:]) - set(COMMANDS):
        raise SystemExit(__doc__)
    print("PySCF", pyscf.__version__, "Basis Set Exchange", bse.version(), flush=True)
    for command in sys.argv[1:]:
        COMMANDS[command]()
