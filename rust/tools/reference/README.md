# Reference values

The engine is checked against [PySCF](https://pyscf.org) 2.15.1, and the optimizer against
[geomeTRIC](https://github.com/leeping/geomeTRIC) 1.1.1. Both are used only here, to write the files
in `rust/fixtures`. Building and testing does not need them.

Run from the git root, with Docker:

```
docker build -t metastudio-reference - < rust/tools/reference/Dockerfile
docker run --rm -v "$PWD:/repo" metastudio-reference hf grids functionals lebedev
docker run --rm -v "$PWD:/repo" metastudio-reference dft ri hessian frequencies
docker run --rm -e OMP_NUM_THREADS=1 -v "$PWD:/repo" metastudio-reference opt
docker run --rm --cpus 8 -e OMP_NUM_THREADS=8 -e MACHINE="your processor" -v "$PWD:/repo" metastudio-reference timing
```

In Git Bash on Windows, put `MSYS_NO_PATHCONV=1` before `docker run` and give the folder as a
Windows path.

| Command | File | Contents |
|---|---|---|
| `hf` | `hf.json` | 30 small molecules, 5 more calculations on water, and K, Fe²⁺ and HBr |
| `dft` | `dft.json` | 10 of the molecules with 5 functionals, unpruned (99,590) grid |
| `ri` | `ri.json` | 4 calculations with density-fitted Coulomb, and their energies without |
| `hessian` | `hessian.json` | Second derivatives of the water energy at HF/6-31G(d) |
| `frequencies` | `frequencies.json` | Harmonic frequencies of 3 molecules at HF/6-31G(d), and of flat urea at HF/STO-3G |
| `opt` | `opt.json` | 36 geometry optimizations with geomeTRIC at HF/6-31G(d) |
| `grids` | `grid_water.json`, `grid_oh.json` | Unpruned (75,302) grids and energies on them |
| `functionals` | `functionals.json` | Functional values at 60 densities |
| `lebedev` | `lebedev.json` | Angular rules with 14, 50, 302 and 590 points |
| `timing` | `timing.json` | α-tocopherol RHF/6-31G(d) |
| `speed` | none | The same, printed instead of written; used by `speed.sh` |

`speed.sh` times this program and PySCF in turns in the same container. See
[BENCHMARKS.md](../../BENCHMARKS.md).

`polyglycine.py` makes the two polyglycine chains in
[metastudio/benchmarks/molecules](../../../metastudio/benchmarks/molecules/README.md). It needs only
Python.

- PySCF reads its basis sets from `crates/meta-basis/data`, so both programs use the same numbers.
  `fetch_basis.py` downloads those files.
- Hartree-Fock energies are the lowest stable solution found from several starting guesses.
- The script stops if a value differs from the tables in the engine plan.
- PySCF scales Cartesian d functions differently. Compare energies and gradients with it, not
  matrix elements.
- `opt` starts from the files in `crates/meta-opt/tests/geometries`, which are 3D conformers from
  PubChem with the CID in the second line, and from a few molecules written in the script. Every
  coordinate is moved at random by up to 0.05 Å, because symmetry can hold an optimizer at a
  geometry that is not a minimum. The script stops if a result is not a minimum.
