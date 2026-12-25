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

To repeat, with Docker: `rust/tools/reference/speed.sh [runs] [threads] [threshold]`
