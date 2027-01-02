# MeTA Studio in Rust

The current version of MeTA Studio, written from the ground up. So far it is a quantum chemistry
engine: Hartree-Fock and density functional energies, gradients, optimized geometries and
vibrational frequencies, from the command line, from Python, and as Rust libraries. The molecular
tailoring approach (MTA) computes the same for large molecules from overlapping fragments. All of it
is described in the [design](../metastudio/docs/superpowers/specs/2026-12-25-metastudio-rust-design.md). The
[desktop application](../metastudio/docs/superpowers/specs/2027-01-01-desktop-application-design.md)
has been started: it shows molecules, but does not calculate yet.

## Use

Rust comes from [rustup.rs](https://rustup.rs); it picks the right version by itself. In this
folder:

```
cargo build --release -p meta-cli
target/release/metastudio energy water.xyz --method b3lyp5 --basis "6-31G*"
target/release/metastudio gradient water.xyz --method hf --basis cc-pvtz --json out.json
target/release/metastudio optimize ethanol.xyz --method hf --basis "6-31G*"
target/release/metastudio frequencies ethanol-opt.xyz --method hf --basis "6-31G*"
```

`metastudio energy --help` lists the options. A calculation that fails prints the reason, and no
energy. The JSON file records every setting next to the results.

`optimize` writes the final geometry to `ethanol-opt.xyz` and every step to `ethanol-opt.jsonl`,
beside the input. If it is stopped or runs out of steps, the same command with `--resume` goes on
where it was; `--max-steps` counts the earlier steps too. Neither file is ever overwritten.

`frequencies` gives the harmonic wavenumbers and the zero-point energy of a molecule that was
optimized with the same method and basis set, for the most common isotopes. It computes 6 gradients
for each atom. Imaginary frequencies are shown as negative, with a warning, because the geometry is
then not a minimum. There is also a warning if the geometry was not optimized. The JSON file has how
each vibration moves the atoms, and the second derivatives.

`fragment` divides a large molecule for the molecular tailoring approach:

```
target/release/metastudio fragment taxol.sdf --goodness 4 --out taxol-fragments.json
```

It shows the fragments, their overlaps with the sign each has in the sum, the R-goodness reached,
and the estimated cost relative to the whole molecule. `--goodness` is how far around every atom
some fragment must reach, in ångström. `--max-atoms` limits the size of a fragment; without it, the
size expected to be fastest is chosen. Bonds are never cut in rings of up to 8 atoms, if multiple,
or to hydrogen. An XYZ file has no bonds, so they are found from distances, and charged groups other
than ammonium and carboxylate need an SDF file that gives their charges.

`--mta` computes the energy or gradient from such fragments, each with hydrogen caps in place of
what was cut off:

```
target/release/metastudio gradient taxol.sdf --method hf --basis "6-31G*" --mta 4
target/release/metastudio gradient taxol.sdf --method hf --basis "6-31G*" --mta --fragments taxol-fragments.json
```

The number is the R-goodness, 4 Å if left out. `--workers` computes several fragments at the same
time, which gains little, because one already uses all threads. A fragment that fails is tried once
more with more SCF iterations. If that fails too, there is no energy, and the message names its
atoms. The gradient is the exact derivative of the energy; `--published-gradient` leaves out the
caps, as in the article of 2006. A molecule with unpaired electrons needs `--radical-atoms`, all in
one group of atoms that is never cut. The JSON file has the energy and gradient of every fragment.

`metastudio optimize` takes the same options. The fragments stay as they are until a new geometry
no longer meets the R-goodness asked for; then new ones are chosen, and a line says so. Given
fragments are kept, with a warning if their R-goodness falls by more than 10%. `--resume` works as
without fragments, and needs the same MTA options.

`metastudio frequencies` takes them too, and differentiates each fragment and overlap on its own.

For Python 3.10 or later:

```
python -m pip install ./crates/meta-py
```

```python
import metastudio as ms

mol = ms.Molecule.from_file("water.xyz")
r = ms.QM(method="hf", basis="6-31g*").gradient(mol)
r.energy     # hartree
r.gradient   # NumPy array, hartree/bohr
r.record     # dictionary of all settings and results

r = ms.QM(method="hf", basis="6-31g*").optimize(mol, history="water.jsonl")
r.steps, r.energy
r.molecule.positions             # NumPy array, ångström
r.molecule.to_file("water-opt.xyz")

r = ms.QM(method="hf", basis="6-31g*").frequencies(r.molecule)   # MTA has it too
r.wavenumbers                    # NumPy array, cm⁻¹, imaginary ones negative
r.modes, r.zero_point_energy, r.record["warnings"]

mol = ms.Molecule.from_file("taxol.sdf")
r = ms.MTA(ms.QM("hf", "6-31g*"), goodness=4.0).gradient(mol)
r.energy, r.record["terms"]
ms.MTA(ms.QM("hf", "6-31g*")).optimize(mol, history="taxol.jsonl")
ms.fragment(mol, goodness=4.0)   # dictionary; MTA also takes it as fragments=
```

Failures raise `metastudio.CalculationError`. Set `RAYON_NUM_THREADS` to limit the threads.

From Rust, `meta_scf::QmEngine` does the same, and `meta_scf` also has the parts it is made of,
orbitals and densities on a grid, and cube files.

### Desktop application

```
cargo build --release -p meta-app
target/release/metastudio-desktop
```

It keeps molecules in a workspace, which is a folder of ordinary files. `New workspace…` makes one in
an empty folder. Then open XYZ, SDF or MOL files, or drop them on the window. The files are copied, so
the originals are never changed. `metastudio-desktop workspace file.sdf` does the same from a command
line, for a workspace that exists.

| | Mouse | Keyboard, when the view has the focus |
|---|---|---|
| Turn | drag | arrow keys |
| Move | drag with the right button | |
| Zoom | wheel | `+` and `-` |
| Pick an atom | click; Shift adds or takes away | |
| Pick all in a box | drag with Shift | |
| Pick nothing | click beside the molecule | Escape |

Picked atoms can be zoomed to or hidden, and their coordinates are listed. Names, charges and
multiplicities can be changed. A removed molecule stays in the folder `.removed` until the workspace is
opened again. If a workspace is already open in another window, it can only be read.

It does not read PDB files, build, fragment or calculate yet. Atoms can be picked only with the mouse.
It needs a graphics driver with Vulkan, Direct3D 12, Metal or OpenGL. So far it has been used only
on Windows.

## What it can do

| | |
|---|---|
| Methods | Hartree-Fock (`hf`), `svwn5`, `pbe`, `pbe0`, `b3lyp5`, `b3lyp-rpa`; restricted for singlets, otherwise unrestricted |
| Large molecules | MTA energies, gradients, optimized geometries and vibrational frequencies with any of the methods, with a correction for charged groups in different fragments |
| Results | Energy, analytic gradient, geometry of lowest energy, harmonic frequencies, zero-point energy, dipole, Mulliken charges; from Rust also orbitals, density and electrostatic potential on a grid |
| Basis sets | STO-3G, 3-21G, the 6-31G and 6-311G families, cc-pVDZ, cc-pVTZ, def2-SVP, def2-TZVP |
| Elements | At most H to Kr, all electrons; each basis set has its own range |
| Files | XYZ, SDF and MOL (V2000), in ångström |
| Computers | Windows, Linux, macOS; AVX2 and NEON are used where present |

- **B3LYP has two names** because programs disagree on it: `b3lyp5` is that of GAMESS, `b3lyp-rpa`
  that of Gaussian. For water they differ by 0.037 hartree.
- **Cartesian or spherical d functions** follow each basis set's own convention: Cartesian for
  3-21G and the 6-31G family, spherical for the others. `--cartesian` and `--spherical` change it.
- **`--density-fitting`** approximates the Coulomb energy, mainly to make `svwn5` and `pbe`
  faster. Every result names the approximation.

## Accuracy

Checked against [PySCF](https://pyscf.org) 2.15.1, whose results are stored in `fixtures`:

| | Agreement |
|---|---|
| Two-electron integrals, every class up to g, with a separate implementation | 1e-12 |
| Hartree-Fock energies, 38 cases | 1e-7 hartree |
| Density functional energies on the same grid, 10 molecules with 5 functionals | 1e-7 hartree |
| Density-fitted energies, 4 cases | 1e-7 hartree |
| Gradients, the same molecules, and finite differences | 1e-6 hartree/bohr |
| Hartree-Fock frequencies, 4 molecules | 0.2 cm⁻¹ |

MTA was compared with the full calculation at HF/STO-3G, in millihartree:

| | R-goodness asked for | Error |
|---|---|---|
| Ac-(Gly)10-NHMe, extended | 3 Å | 1.12 |
| | 5 Å | 0.19 |
| Ac-(Gly)10-NHMe, α-helix | 3 Å | 9.44 |
| | 5 Å | 0.002 |
| α-tocopherol | 3 Å | 0.006 |
| | 5 Å | 0.001 |
| Zwitterionic (Gly)12, extended | 4 Å | 4.56; 16.84 without the correction for charged groups |

At HF/6-31G(d), for eight molecules of 51 to 152 atoms, again in millihartree:

| | 3 Å | 4 Å | 5 Å | Time at 4 Å, relative to the full calculation |
|---|---|---|---|---|
| Folic acid | 2.47 | 0.01 | 0.03 | 0.91 |
| Cholesterol | 0.004 | 0.003 | 0.002 | 2.21 |
| α-Tocopherol | 0.001 | −0.004 | −0.003 | 0.77 |
| β-Carotene | 0.06 | 0.03 | −0.004 | 0.55 |
| Taxol | 0.78 | 0.33 | 0.07 | 0.94 |
| α-Cyclodextrin | 5.49 | 0.23 | −0.99 | 1.22 |
| Ac-(Gly)20-NHMe, extended | 4.34 | 4.89 | 1.12 | 0.39 |
| Ac-(Gly)20-NHMe, α-helix | 68.46 | 17.26 | 9.47 | 0.82 |

Optimizing α-tocopherol at HF/STO-3G with MTA at 4 Å took as many steps as in full, 32, and gave the
same bond lengths within 0.0001 Å.

The 54 frequencies of hexane at HF/STO-3G from two fragments with an R-goodness of at least 3 Å
differ from those of the full calculation by 0.08 cm⁻¹ on average and 0.60 cm⁻¹ at most.

Optimized geometries were compared with those of [geomeTRIC](https://github.com/leeping/geomeTRIC)
1.1.1 for 36 molecules, ions and clusters at HF/6-31G(d). Energies agree within 2e-6 hartree and
bond lengths within 0.001 Å. It took 393 evaluations of the energy and gradient, geomeTRIC 491, or
387 and 418 without the methyl radical, where geomeTRIC needs very many. Neon with water was left
out of the comparison of results, because Hartree-Fock hardly binds it.

The default grid has fewer points than the one used for that comparison. For water it changes
energies by up to 2e-5 hartree.

## Speed

α-tocopherol (81 atoms, 565 functions), Hartree-Fock/6-31G(d), 8 threads of an Intel i9-13900H,
one run of each program on 25 December 2026:

| Seconds | MeTA Studio | PySCF |
|---|---|---|
| SCF | 92.5 | 239.2 |
| Gradient | 25.5 | 194.8 |

This is one molecule and one basis set; others may compare differently. Density functionals were
not compared with PySCF for speed.

Optimizing the same molecule at HF/STO-3G took 32 steps and 16 minutes with 8 threads, in one run.

[BENCHMARKS.md](BENCHMARKS.md) has the details.

## Known limits

- No effective core potentials, so nothing heavier than krypton.
- No dispersion correction or MP2 yet.
- No gradients with density fitting, or for g functions, and so no frequencies.
- Frequencies are harmonic, without infrared intensities or thermochemistry. They come from
  differences of gradients, which takes long for large molecules, and a run that is stopped starts
  again from the beginning.
- An SCF finds a solution near its starting guess. For difficult open shells that need not be the
  lowest one.
- An optimization finds a minimum near the start, not the lowest one. A symmetric start can end at
  a point that is not a minimum, as flat urea does. `metastudio frequencies` shows that; then
  move the atoms a little and optimize again.
- No constraints, transition states or periodic systems.
- MTA has no error bound. The errors above are experience with a few molecules, so check a new kind of
  molecule with a higher R-goodness. The interaction of atoms that are in no fragment together is
  missing, which matters most where many dipoles point the same way, as in a helix. The correction
  for charged groups is approximate, and leaves several millihartree.
- Compact molecules need more R-goodness than extended ones, and on one computer may take longer with
  MTA than without, as cholesterol and α-cyclodextrin do. The estimated cost is usually within 30%,
  but was too low by a third or more for a long chain with B3LYP. MTA gives no dipole or charges.
  With `--max-atoms`, an optimization ends with an error if a new geometry needs
  larger fragments.
- In Python, Ctrl+C takes effect only when the calculation has ended, or the present step of an
  optimization, the present fragment, or the present gradients of a frequency calculation.
- The potential on a grid is computed point by point and is slow for large molecules.

## Development

| Crate | Contents |
|---|---|
| `meta-mol` | Molecules, files, and the interface of all energy models |
| `meta-basis` | Basis sets |
| `meta-ints` | Integrals and their derivatives; `codegen` writes the kernels during the build |
| `meta-scf` | SCF, functionals, gradients, properties, the engine |
| `meta-opt` | Geometry optimization with any energy model |
| `meta-mta` | The molecular tailoring approach: fragments, their signs and caps, energies, gradients, second derivatives and vibrations |
| `meta-view` | Drawing molecules, and finding the atom at a point |
| `meta-app` | The desktop application `metastudio-desktop` |
| `meta-cli` | The `metastudio` command |
| `meta-py` | The `metastudio` Python package |

```
cargo test --workspace --release                                            # about a minute
cargo test --workspace --release -- --ignored                               # slow tests, about a quarter of an hour
cargo test --release -p meta-scf --test acceptance -- --ignored             # the design's requirements
cargo test --release -p meta-mta --test acceptance -- --ignored             # those of MTA
cargo run --release -p meta-app --example speed                               # how fast the window draws, 15 s
python tools/mta-benchmark.py trend                                         # MTA in full, hours
python -m pytest crates/meta-py/tests                                       # after installing the package
```

[tools/reference](tools/reference/README.md) makes the reference values again.
