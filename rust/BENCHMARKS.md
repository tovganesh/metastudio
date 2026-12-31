# Benchmarks

## Hartree-Fock against PySCF

α-tocopherol, RHF/6-31G(d), 565 Cartesian functions, SCF converged to 1e-8 hartree, integrals
recomputed when needed. Both programs ran in the same Linux container image with 8 threads and
`--cpus 8`. Each figure is the median of three runs, in seconds.

| | MeTA Studio | PySCF 2.15.1 | Ratio |
|---|---|---|---|
| One full Coulomb and exchange build, converged density | 9.97 | 23.8 | 0.42 |
| Whole SCF | 94.8 | 245.2 | 0.39 |
| Iterations | 13 | 11 | |
| Energy, hartree | −1276.98266423 | −1276.98266424 | |

The plan asked for at most 3 times PySCF's time, and hoped for 2.

Each program used its own screening threshold: 1e-11 for Coulomb and 1e-10 for exchange here, and
1e-13 in PySCF. With 1e-13 here too:

| | MeTA Studio | Ratio |
|---|---|---|
| One full build | 13.47 | 0.57 |
| Whole SCF | 137.8 | 0.56 |
| Energy, hartree | −1276.98266424 | |

All runs, in order:

| | Full build | Whole SCF |
|---|---|---|
| MeTA Studio | 9.61, 10.44, 9.97 | 88.2, 102.7, 94.8 |
| PySCF | 24.51, 23.77, 23.80 | 266.8, 245.2, 241.4 |
| MeTA Studio, 1e-13 | 12.63, 13.47, 13.49 | 128.8, 137.8, 138.8 |

- The first two rows were run in turns, the third right after them.
- Screening computed 101 million of 842 million shell quartets, or 129 million with 1e-13.
- 25 December 2026, Intel Core i9-13900H, AVX2, Docker 29.6.1 on Windows 11 (WSL 2), Rust 1.98.1.
  The computer was otherwise nearly idle, but not reserved for this.
- One molecule and one basis set. Basis sets with many f functions may compare less well, because
  those integrals gain least from AVX2.

## Hartree-Fock gradient against PySCF

The same molecule, basis set, container and number of threads. One run of each program, in
seconds.

| | MeTA Studio | PySCF 2.15.1 | Ratio |
|---|---|---|---|
| Gradient, after the SCF | 32.4 | 311.7 | 0.10 |

- The computer was less idle than for the table above. PySCF's full build took 34.4 instead of
  23.8, and its SCF 292.3 instead of 245.2; here the build took 12.6 instead of 9.97, and the SCF
  113.6 instead of 94.8. The two programs ran about two hours apart. An earlier run of its gradient, while other
  programs were running, took 292.3.
- Here shell quartets are left out when their integrals times the density are estimated below
  1e-12. PySCF used its default settings.
- With the SCF of both programs converged further, to an orbital gradient of 1e-7 here and 1e-6
  in PySCF, all 243 components agree to 1.1e-7 hartree per bohr. After an SCF with the default
  settings here, they are within 3.0e-6 of the same reference.

## B3LYP

The same molecule and basis set, with the default (75,302) pruned grid of 836,889 points. One run
of this program directly on Windows with 20 threads, in seconds, so not comparable with the tables
above. PySCF was not timed.

| | B3LYP (VWN5) | Hartree-Fock |
|---|---|---|
| Whole SCF, 13 iterations | 89.4 | 75.7 |
| Gradient | 25.1 | 20.3 |
| Energy, hartree | −1284.75981804 | −1276.98266423 |

## Density-fitted Coulomb

PBE/def2-SVP on the same molecule, 684 spherical functions, default grid, run directly on Windows
with 20 threads. Whole calculations with `metastudio energy`, in seconds.

| | Exact Coulomb | Density-fitted |
|---|---|---|
| Runs, in order | 123.0, 137.4 | 33.4, 36.6, 37.2 |
| Iterations | 15 | 15 |
| Energy, hartree | −1282.97211625 | −1282.97364111 |

- Fitting changes the energy by 1.5e-3 hartree, 1.9e-5 for each atom.
- With exact Coulomb this took 23 iterations, and 167.7 and 172.8 s, until the energy was made
  insensitive to the integrals left out between full rebuilds. They had kept it moving by a few
  1e-8 hartree, more than the threshold of 1e-8, after the orbitals had converged.
- The runs with exact Coulomb were made later than those with fitting, on the same machine.

## Geometry optimization against geomeTRIC

Evaluations of energy and gradient until convergence, at HF/6-31G(d), from the same starts and with
the same four limits. Every start was moved at random by up to 0.05 Å. geomeTRIC 1.1.1 used energies
from PySCF.

| | Here | geomeTRIC |
|---|---|---|
| All 36 | 393 | 491 |
| Without the methyl radical | 387 | 418 |

| | Here | geomeTRIC | | Here | geomeTRIC | | Here | geomeTRIC |
|---|---|---|---|---|---|---|---|---|
| 2-butyne | 7 | 8 | ethylene-glycol | 8 | 10 | phosphoric-acid | 16 | 25 |
| acetic-acid | 10 | 8 | formamide | 11 | 11 | propyne | 8 | 8 |
| acetone | 11 | 12 | formic-acid | 11 | 10 | urea | 19 | 29 |
| acetonitrile | 6 | 5 | furan | 12 | 11 | water | 6 | 5 |
| acetylene | 8 | 7 | glycine | 11 | 12 | water-dimer | 28 | 27 |
| alanine | 15 | 16 | hydrogen-cyanide | 6 | 5 | water-trimer | 19 | 19 |
| ammonia | 4 | 5 | hydrogen-peroxide | 8 | 8 | hf-dimer | 10 | 10 |
| benzene | 15 | 11 | ketene | 8 | 7 | co2-water | 29 | 26 |
| butane | 7 | 9 | methanethiol | 6 | 9 | neon-water | 37 | 36 |
| carbon-dioxide | 8 | 5 | methanol | 6 | 9 | hydronium | 5 | 10 |
| cyclopropane | 6 | 9 | methylamine | 5 | 10 | methyl | 6 | 73 |
| ethanol | 6 | 9 | norbornane | 7 | 11 | bent-hcn | 8 | 6 |

- Energies agree within 2e-6 hartree, bond lengths within 0.001 Å and, for single molecules, bond
  angles within 0.3°. Neon with water is not compared: Hartree-Fock hardly binds it.
- The two look at different steps to decide on convergence. geomeTRIC takes the last step, this
  program the next one, which it then does not make. That saves about one evaluation.
- The geometries compared are true minima: their second derivatives, from PySCF, show no direction
  in which the energy falls.

## Optimizing a large molecule

α-tocopherol (81 atoms) at HF/STO-3G from its PubChem conformer, with `metastudio optimize` and
8 threads, directly on Windows on the Intel i9-13900H. One run.

| | |
|---|---|
| Evaluations of energy and gradient | 32 |
| Time | 936 s |
| Of that, the optimizer itself | about 8 s, 0.9% |
| First energy, hartree | −1261.71424328 |
| Last energy, hartree | −1261.77879194 |

A second run was killed after 16 steps and continued with `--resume`. It also took 32 steps in all,
and ended with the same energy within 1e-9 hartree and all distances within 2e-5 bohr. The time of
the optimizer itself is that of going through the finished history file again, without the one
calculation that this makes.

## Molecular tailoring approach against full calculations

Energies and gradients from fragments, compared with this program's own full calculation at the same
geometry. The geometries are those in
[`benchmarks/molecules`](../metastudio/benchmarks/molecules/README.md): the two polyglycines,
Ac-(Gly)20-NHMe, as generated, the others optimized at HF/STO-3G. Energy errors are in millihartree,
gradient errors in hartree/bohr. Cost is time relative to the full calculation. Terms are the
fragments and their overlaps, and sizes are in atoms.

HF/6-31G(d):

| Molecule | Asked, Å | Reached, Å | Fragments / terms | Largest fragment | Energy error | Gradient, largest | Gradient, rms | Cost, estimated | Cost, measured |
|---|---|---|---|---|---|---|---|---|---|
| Folic acid | 3 | 3.71 | 2 / 3 | 31 | 2.474 | 7.8e-3 | 1.2e-3 | 0.68 | 0.75 |
|  | 4 | 4.04 | 2 / 3 | 33 | 0.005 | 2.2e-4 | 5.5e-5 | 0.83 | 0.91 |
|  | 5 | 5.63 | 2 / 3 | 35 | 0.031 | 2.1e-4 | 5.0e-5 | 0.97 | 1.08 |
| Cholesterol | 3 | 3.82 | 2 / 3 | 64 | 0.004 | 6.1e-5 | 7.7e-6 | 0.87 | 0.98 |
|  | 4 | 4.50 | 2 / 3 | 68 | 0.003 | 2.4e-5 | 3.7e-6 | 1.90 | 2.21 |
|  | 5 | 6.03 | 2 / 3 | 68 | 0.002 | 1.7e-5 | 2.4e-6 | 2.15 | 2.51 |
| α-Tocopherol | 3 | 3.71 | 2 / 3 | 49 | 0.001 | 5.0e-5 | 8.4e-6 | 0.65 | 0.64 |
|  | 4 | 4.05 | 2 / 3 | 58 | −0.004 | 3.3e-5 | 3.6e-6 | 0.80 | 0.77 |
|  | 5 | 5.04 | 2 / 3 | 56 | −0.003 | 2.4e-5 | 3.5e-6 | 0.90 | 0.81 |
| β-Carotene | 3 | 3.50 | 4 / 7 | 35 | 0.063 | 5.0e-4 | 7.9e-5 | 0.44 | 0.43 |
|  | 4 | 4.14 | 4 / 7 | 39 | 0.028 | 3.4e-4 | 4.8e-5 | 0.56 | 0.55 |
|  | 5 | 5.58 | 3 / 5 | 48 | −0.004 | 8.7e-5 | 1.2e-5 | 0.75 | 0.73 |
| Taxol | 3 | 3.08 | 2 / 3 | 89 | 0.776 | 1.6e-3 | 2.2e-4 | 0.74 | 0.73 |
|  | 4 | 4.09 | 2 / 3 | 102 | 0.325 | 6.8e-4 | 7.8e-5 | 0.99 | 0.94 |
|  | 5 | 5.07 | 2 / 3 | 109 | 0.073 | 1.1e-4 | 1.6e-5 | 1.75 | 1.87 |
| α-Cyclodextrin | 3 | 3.01 | 6 / 12 | 45 | 5.492 | 3.1e-3 | 7.6e-4 | 0.70 | 0.58 |
|  | 4 | 4.19 | 3 / 7 | 93 | 0.228 | 5.8e-4 | 1.4e-4 | 1.37 | 1.22 |
|  | 5 | 5.01 | 2 / 3 | 105 | −0.991 | 1.1e-3 | 1.6e-4 | 1.75 | 1.56 |
| Polyglycine, extended | 3 | 3.73 | 9 / 17 | 30 | 4.342 | 3.4e-3 | 8.8e-4 | 0.20 | 0.25 |
|  | 4 | 4.89 | 9 / 17 | 35 | 4.889 | 1.7e-3 | 4.6e-4 | 0.31 | 0.39 |
|  | 5 | 6.11 | 5 / 9 | 46 | 1.116 | 6.5e-4 | 1.5e-4 | 0.41 | 0.51 |
| Polyglycine, α-helix | 3 | 3.42 | 5 / 9 | 47 | 68.462 | 9.1e-3 | 2.3e-3 | 0.51 | 0.51 |
|  | 4 | 4.27 | 2 / 3 | 99 | 17.259 | 3.3e-3 | 6.3e-4 | 0.74 | 0.82 |
|  | 5 | 5.23 | 2 / 3 | 108 | 9.473 | 1.6e-3 | 3.5e-4 | 0.91 | 1.00 |

B3LYP/6-31G(d) (`b3lyp5`):

| Molecule | Asked, Å | Reached, Å | Fragments / terms | Largest fragment | Energy error | Gradient, largest | Gradient, rms | Cost, estimated | Cost, measured |
|---|---|---|---|---|---|---|---|---|---|
| α-Tocopherol | 4 | 4.05 | 2 / 3 | 58 | −0.004 | 2.6e-5 | 2.8e-6 | 0.80 | 0.87 |
| Polyglycine, extended | 4 | 4.89 | 9 / 17 | 35 | 6.500 | 1.8e-3 | 4.9e-4 | 0.31 | 0.50 |
| Polyglycine, α-helix | 4 | 4.27 | 2 / 3 | 99 | 15.438 | 2.7e-3 | 5.2e-4 | 0.74 | 0.81 |

- **Trend.** As in the published work, extended molecules need less R-goodness than compact ones. The
  gradient error (rms) falls from 3 to 5 Å for all eight molecules, and the energy error for all but
  α-tocopherol, where it stays below 0.005 millihartree.
- **The helix** still has 9.5 millihartree at 5 Å. All its dipoles point the same way, and MTA leaves
  out the interaction of atoms that are in no fragment together. Coulomb's law with the Mulliken
  charges of the full calculation, and with caps that carry the charge of what they replace, gives 52,
  13 and 6 millihartree at 3, 4 and 5 Å, where 68, 17 and 9.5 were found.
- **The extended chain** is no better at 4 Å than at 3 Å: 4.9 and 4.3 millihartree. The same estimate
  gives 5.2 at 4 Å and 1.0 at 5 Å, where 1.1 was found, so there it is the same missing interaction.
  At 3 Å it gives only −0.8, so that error is of short range. The gradient error halves from 3 to 4 Å.
  A chain of 20 glycines needs 5 Å or more for about a millihartree.
- **α-Cyclodextrin** is better at 4 Å than at 5 Å: 0.23 and −0.99 millihartree. The error changes its
  sign in between, so the value at 4 Å is partly luck. Every R-goodness cuts the ring of sugars at
  other bonds, and at 5 Å the largest gradient errors are on and next to the atoms where it is cut.
  With STO-3G, the errors at 3, 3.5, 4, 4.5, 5, 5.5 and 6 Å are 3.34, 0.74, 0.23, 0.12, −0.56, −0.33
  and 0.14: they fall quickly at first, then stay at a few tenths of a millihartree.

Energy errors of MTA are sums of positive and negative parts. A small one can be luck; the gradient
error is the better guide.

### Speed

Large molecules at HF/6-31G(d), energy and gradient in seconds, two runs of each in turns:

| Molecule | Functions | In full | MTA, 4 Å | Ratio |
|---|---|---|---|---|
| Taxol | 1032 | 660.0, 677.4 | 636.7, 624.6 | 0.94 |
| α-Cyclodextrin | 1110 | 634.9, 613.8 | 778.9, 745.6 | 1.22 |
| Polyglycine, extended | 1409 | 416.7, 399.2 | 160.8, 155.0 | 0.39 |
| Polyglycine, α-helix | 1409 | 978.2, 953.0 | 775.3, 804.9 | 0.82 |

**The design asks MTA to be faster than the full calculation from 1,000 functions. α-Cyclodextrin is
not**, and taxol is only just. On one computer the terms run one after another, and in a compact
molecule the fragments overlap so much that together they are as much work as the whole. Several
computers would gain more, because the terms are independent.

All runs, in seconds, in the order they were made:

| Molecule | Functions | In full | 3 Å | 4 Å | 5 Å |
|---|---|---|---|---|---|
| Folic acid | 518 | 66.9 | 50.0 | 60.6 | 72.3 |
| Cholesterol | 512 | 104.8 | 103.1 | 231.5 | 263.4 |
| α-Tocopherol | 565 | 110.9 | 71.0 | 85.7 | 90.0 |
| β-Carotene | 712 | 161.6 | 68.8 | 88.2 | 118.2 |
| Taxol | 1032 | 660.0, 677.4 | 491.3 | 636.7, 624.6 | 1249.1 |
| α-Cyclodextrin | 1110 | 634.9, 613.8 | 359.7 | 778.9, 745.6 | 975.8 |
| Polyglycine, extended | 1409 | 416.7, 399.2 | 101.8 | 160.8, 155.0 | 209.2 |
| Polyglycine, α-helix | 1409 | 978.2, 953.0 | 493.7 | 775.3, 804.9 | 961.8 |
| α-Tocopherol, B3LYP | 565 | 155.1, 147.2 |  | 138.9, 125.1 |  |
| Polyglycine, extended, B3LYP | 1409 | 495.6, 476.7 |  | 240.7, 249.4 |  |
| Polyglycine, α-helix, B3LYP | 1409 | 1438.7 |  | 1158.5 |  |

- 31 December 2026, Intel Core i9-13900H, 20 threads, directly on Windows 11, on mains power, with
  the computer otherwise idle. No run was on battery.
- Windows may keep a program without a window on the slow cores. The energy of α-tocopherol
  at HF/STO-3G with MTA then took 28.0 instead of 6.1 s. `tools/mta-benchmark.py` asks Windows not to; older timings on this page did
  not control for this.
- Only the times with two figures were repeated. The two differ by at most 11%, and by at most 5%
  for the large molecules.

### Estimated cost

The estimate is Σ w^2.2 over the terms, relative to the whole molecule, with w the number of heavy
atoms and a sixth of the hydrogens and caps. It was chosen from earlier timings. All 24 estimates for
Hartree-Fock are within 27% of the time measured. With B3LYP the extended chain took 0.50 instead of
0.31, probably because the full calculation of a long chain gains most from what can be left out.

A new fit to all 27 gives an exponent of 2.04 and no weight for hydrogen. It lowers the typical error
only from 16% to 13%, and would choose the same fragments in all 24 cases. The model stays as it is.

### The same minimum

α-Tocopherol at HF/STO-3G, optimized from its PubChem conformer in full and with MTA at 4 Å:

| | In full | MTA |
|---|---|---|
| Evaluations of energy and gradient | 32 | 32 |
| Last energy, hartree | −1261.77879194 | −1261.77879471 |
| Changes of fragments | | 0 |

All 82 bond lengths agree within 1.1e-5 Å, and all distances between atoms within 7.1e-4 Å.

To repeat: `python tools/mta-benchmark.py trend`, then `speed` and `dft`, about six hours in all. The
helix was run once with B3LYP here; the script now does it twice.

## The speed gate again, with the finished engine

As in the first two tables, α-tocopherol RHF/6-31G(d) with 8 threads in the same container. One
run of each program, one right after the other.

| | MeTA Studio | PySCF 2.15.1 | Ratio |
|---|---|---|---|
| One full build, median of 3 | 9.82 | 23.11 | 0.42 |
| Whole SCF | 92.5 | 239.2 | 0.39 |
| Gradient | 25.5 | 194.8 | 0.13 |
| Energy, hartree | −1276.98266423 | −1276.98266424 | |

To repeat the comparisons with PySCF, with Docker: `rust/tools/reference/speed.sh [runs] [threads] [threshold]`
