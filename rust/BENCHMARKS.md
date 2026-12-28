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
