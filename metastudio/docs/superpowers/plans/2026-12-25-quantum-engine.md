# Quantum Engine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a Hartree-Fock and DFT engine in Rust, with energies and analytic gradients, usable from the command line and Python.

**Architecture:** Four library crates (`meta-mol`, `meta-basis`, `meta-ints`, `meta-scf`) with `meta-cli` and `meta-py` on top. Two-electron integrals are evaluated in SIMD batches of whole shell quartets, by generated Head-Gordon-Pople (HGP) kernels for s, p and d, and by Rys quadrature above that. A separate, slow McMurchie-Davidson implementation checks every integral class.

**Tech Stack:** Rust 1.98 (edition 2024), faer 0.24, rayon 1.12, serde/serde_json 1, thiserror 2, clap 4.6, pyo3 0.30 with maturin; dev only: approx 0.7, proptest 1.12, criterion 0.8. Python and PySCF 2.15.1 only to regenerate reference files.

**Spec:** `metastudio/docs/superpowers/specs/2026-12-25-metastudio-rust-design.md`, sections 4, 5 and 10.

Paths are relative to the git root, which is one level above the Java project folder `metastudio/`. Items marked **(my call)** are Claude's choices.

## Global Constraints

- **PRs only.** Nothing is pushed to `master`. Each milestone below is one branch and one pull request. The author approves; nobody merges or enables auto-merge without the author's word.
- **The Java code is permanent.** Never remove, move or edit anything under `metastudio/src`, `metastudio/lib` or the rest of the Java project. All Rust goes in `rust/`.
- **No paper PDFs in the repository.** Cite by DOI.
- Published MTA numbers are trends, never test targets.
- No function-by-function two-electron integrals in production code.
- Integrals, SCF, grids and functionals are our own code. Link no integral or functional library.
- Units inside the library are bohr and hartree. Files and the user interface use ångström. 1 bohr = 0.529177210903 Å.
- A calculation that does not converge returns an error, never an energy.
- Unsupported or invalid input returns an error saying what to change. Library code does not panic on user input.
- SCF defaults: energy change below 1e-8 hartree and largest orbital-gradient element below 1e-6.
- Platforms: Windows, Linux, macOS. SIMD: AVX2, NEON and a portable fallback, chosen at run time.
- The everyday test suite finishes in about a minute. Longer tests are marked `#[ignore]` and run with `cargo test --release -- --ignored`.
- Licence MIT; dependencies must be compatible.
- Run commands from `rust/`. Commit messages and PR descriptions carry no AI attribution lines.

## Review Focus

Inputs the design implies but does not spell out, most likely first. Each has a test in the task named.

1. **Impossible charge or multiplicity**, such as neutral water as a doublet: a clear error before any integral is computed. (Task 1)
2. **Basis set lacking an element**, such as potassium in cc-pVTZ: an error naming both, not a missing-shell calculation. (Task 2)
3. **Coincident atoms** in a bad file: an error naming the two atoms, not `inf` or `NaN`. (Task 1)
4. **No electrons of one spin**, such as H or H2+: a correct UHF or UKS energy, no empty-matrix panic. (Tasks 10 and 15)
5. **Near-dependent diffuse basis sets**: the calculation converges and reports how many functions were dropped. (Task 9)

## Conventions every task relies on (my call)

- **Matrices:** `faer::Mat<f64>`. Coordinates are `[f64; 3]`.
- **Cartesian order:** p is x, y, z; d is xx, xy, xz, yy, yz, zz; higher shells continue in that lexicographic order.
- **Spherical order:** m = −l … +l, except p, which stays x, y, z.
- **Normalization:** every contracted function, Cartesian or spherical, has self-overlap 1. PySCF scales Cartesian d differently, so compare energies and gradients with it, not Cartesian matrix elements.
- **SP shells** are split into an s and a p shell. Each column of a general contraction is its own shell, with zero coefficients removed.
- **Integral notation** is chemists' (ab|cd).
- **Density** is the total density for `Restricted`, with trace(DS) equal to the electron count.

## Milestones

| PR | Branch | Tasks | What the author can check |
|---|---|---|---|
| 0 | `docs/rust-design` | none | The design, this plan and `benchmarks/molecules/` |
| 1 | `engine/foundations` | 1–3 | Reads molecules and basis sets |
| 2 | `engine/integrals` | 4–7 | Every integral class agrees with the independent version |
| 3 | `engine/hartree-fock` | 8–11 | HF energies match PySCF. **Speed gate** |
| 4 | `engine/hf-gradients` | 12 | Forces match finite differences |
| 5 | `engine/dft` | 13–16 | DFT energies and forces |
| 6 | `engine/interfaces` | 17–20 | Command line, Python, properties, RI-J, full acceptance |

Each PR starts from the current `master` after the previous one is merged. If one is still awaiting review, base the next branch on it and say so in the description. Every PR description lists what was tested and its numbers.

- [x] **PR 0:** create branch `docs/rust-design`, add only `metastudio/docs/superpowers/` and `metastudio/benchmarks/`, push the branch, and open the PR. Do not add `metastudio/.claude/`.

## File map

```
rust/
  Cargo.toml                    workspace, shared versions
  rust-toolchain.toml           1.98.1
  crates/meta-mol/src/          element.rs molecule.rs io/{mod,xyz,sdf}.rs model.rs error.rs
  crates/meta-basis/src/        library.rs shell.rs spherical.rs error.rs
  crates/meta-basis/data/       one JSON file per basis set, from the Basis Set Exchange
  crates/meta-ints/build.rs     runs the kernel generator
  crates/meta-ints/codegen/     recurrence planner and Rust emitter
  crates/meta-ints/src/         boys.rs one_electron.rs pair.rs hgp.rs rys.rs simd.rs engine.rs deriv.rs oracle.rs
  crates/meta-scf/src/          jk.rs orth.rs guess.rs diis.rs scf.rs gradient.rs properties.rs ri.rs method.rs engine.rs
  crates/meta-scf/src/dft/      lebedev.rs grid.rs functional.rs xc.rs
  crates/meta-cli/src/main.rs
  crates/meta-py/               pyo3 crate and pyproject.toml
  fixtures/                     reference values as JSON
  tools/reference/              Dockerfile, make_fixtures.py, fetch_basis.py
.github/workflows/rust.yml
```

## Reference values

Generated on 2026-12-25 with PySCF 2.15.1 and Basis Set Exchange 0.12 data, SCF tolerance 1e-12. Task 3 stores these and more as fixtures.

**Water** (bohr): O (0, −0.143225816552, 0); H (±1.638036840407, 1.136548822547, 0). Nuclear repulsion 8.002367061811.

| Method, basis | Functions | Energy (hartree) | Gradient O y | Gradient H(+x) x |
|---|---|---|---|---|
| RHF/STO-3G | 7 | −74.9420799540 | −0.09744138 | 0.08630006 |
| RHF/6-31G(d), Cartesian | 19 | −75.9747482612 | −0.12337522 | 0.08617364 |
| RHF/6-31G(d), spherical | 18 | −75.9736804699 | −0.12252540 | 0.08559753 |
| RHF/cc-pVTZ | 58 | −76.0179218512 | −0.13080050 | 0.09063931 |
| RHF/def2-TZVP | 43 | −76.0205776849 | −0.13081203 | 0.08925696 |

Water/STO-3G dipole 1.533998 D; Mulliken charges O −0.253146, H 0.126573.

**OH radical** (O at origin, H at z = 1.8331 bohr), 6-31G(d) Cartesian: UHF −75.3821418719, ⟨S²⟩ 0.755341, gradient on H z 0.01204246. UKS B3LYP(VWN5) −75.6899656517.

**Water, 6-31G(d) Cartesian, PySCF (75,302) grid without pruning:**

| Functional | Energy (hartree) | Gradient O y, with grid response |
|---|---|---|
| SVWN5 | −75.8246640011 | −0.08221910 |
| PBE | −76.3025386209 | −0.07865589 |
| B3LYP, VWN5 | −76.3486224275 | −0.08853245 |
| B3LYP, VWN-RPA | −76.3856338728 | −0.08881073 |
| PBE0 | −76.3001127710 | −0.09484669 |

---

# PR 1: foundations

### Task 1: Workspace and molecules

**Files:** Create `rust/Cargo.toml`, `rust/rust-toolchain.toml`, `rust/.gitignore` (`/target`), `.github/workflows/rust.yml`, `rust/crates/meta-mol/**`. Tests in `rust/crates/meta-mol/tests/molecule.rs`.

**Interfaces — Produces:**

```rust
pub const BOHR_IN_ANGSTROM: f64 = 0.529177210903;
pub struct Element(u8);                       // atomic number 1..=118
impl Element { pub fn from_symbol(s: &str) -> Result<Self, MolError>; pub fn symbol(self) -> &'static str;
               pub fn z(self) -> u8; pub fn covalent_radius(self) -> f64; /* bohr */ }
pub struct Atom { pub element: Element, pub position: [f64; 3] }        // bohr
pub struct Molecule { /* private: atoms, charge, multiplicity, bonds */ }
impl Molecule {
    pub fn new(atoms: Vec<Atom>, charge: i32, multiplicity: u32) -> Result<Self, MolError>;
    pub fn atoms(&self) -> &[Atom];  pub fn charge(&self) -> i32;  pub fn multiplicity(&self) -> u32;
    pub fn electrons(&self) -> (usize, usize);              // (alpha, beta)
    pub fn bonds(&self) -> &[Bond];                         // from file, else empty
    pub fn nuclear_repulsion(&self) -> f64;
    pub fn nuclear_repulsion_gradient(&self) -> Vec<[f64; 3]>;
    pub fn with_positions(&self, p: &[[f64; 3]]) -> Result<Self, MolError>;
}
pub struct Bond { pub i: usize, pub j: usize, pub order: BondOrder }
pub enum BondOrder { Single, Double, Triple, Aromatic }
pub fn read_xyz(text: &str, charge: i32, multiplicity: u32) -> Result<Molecule, MolError>;
pub fn read_sdf(text: &str, multiplicity: u32) -> Result<Molecule, MolError>;   // V2000, charge from M  CHG
pub fn write_xyz(m: &Molecule, comment: &str) -> String;
pub enum Need { Energy, Gradient }
pub struct Evaluation { pub energy: f64, pub gradient: Option<Vec<[f64; 3]>>, pub warnings: Vec<String> }
pub trait EnergyModel: Send + Sync {
    fn evaluate(&self, m: &Molecule, need: Need) -> Result<Evaluation, ModelError>;
}
pub struct ModelError { pub message: String, pub source: Option<Box<dyn std::error::Error + Send + Sync>> }
```

`MolError` variants: `UnknownElement(String)`, `Parse { line, message }`, `CoincidentAtoms { i, j, distance }`, `BadMultiplicity { electrons, multiplicity }`, `NoElectrons`, `Empty`, `NotFinite { atom }`, `AtomCount { expected, found }`. Atoms closer than 0.1 bohr are coincident.

- [x] **Step 1:** Create the workspace and a CI workflow that runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace --release` on `windows-latest`, `ubuntu-latest` and `macos-latest` (ARM, so NEON is exercised). Trigger on pull requests touching `rust/**`.
- [x] **Step 2: Write the failing tests**

```rust
#[test] fn water_repulsion()        { assert_abs_diff_eq!(water().nuclear_repulsion(), 8.002367061811, epsilon = 1e-11); }
#[test] fn repulsion_gradient_matches_finite_difference()   // step 1e-4 bohr, epsilon 1e-7, every coordinate
#[test] fn neutral_water_doublet_is_rejected()  { assert!(matches!(water_with(0, 2), Err(MolError::BadMultiplicity { electrons: 10, multiplicity: 2 }))); }
#[test] fn coincident_atoms_are_named()         // atoms 0 and 2 at the same point → CoincidentAtoms { i: 0, j: 2, .. }
#[test] fn hydrogen_cation_has_one_alpha()      // H2+, charge 1, multiplicity 2 → electrons() == (1, 0)
#[test] fn bare_proton_is_rejected()            // NoElectrons
#[test] fn xyz_round_trip()                     // positions survive write then read within 1e-8 bohr
#[test] fn reads_benchmark_sdf()                // ../../../metastudio/benchmarks/molecules/taxol.sdf → 113 atoms, C47H51NO14
#[test] fn xyz_with_missing_line_reports_line() // count says 3, file has 2 → Parse error, no panic
#[test] fn windows_line_endings_are_accepted()  // same molecule from \r\n text
```

- [x] **Step 3:** Run `cargo test -p meta-mol`. Expected: does not compile, names missing.
- [x] **Step 4:** Implement the interface above.
- [x] **Step 5:** Run `cargo test -p meta-mol`. Expected: all pass.
- [x] **Step 6:** Commit: `add Rust workspace and molecule model`.

### Task 2: Basis sets

**Files:** Create `rust/crates/meta-basis/**`, `rust/tools/reference/fetch_basis.py`. Tests in `rust/crates/meta-basis/tests/basis.rs`.

**Interfaces**
- Consumes: `Molecule`, `Element`.
- Produces:

```rust
pub enum AngularKind { Cartesian, Spherical }
pub struct Shell { pub atom: usize, pub l: u8, pub center: [f64; 3],
                   pub exps: Vec<f64>, pub coefs: Vec<f64>,   // coefs include primitive and contraction normalization
                   pub offset: usize }                          // first basis function index
pub struct BasisSet { /* private */ }
impl BasisSet {
    pub fn load(name: &str, m: &Molecule, kind: Option<AngularKind>) -> Result<Self, BasisError>;
    pub fn from_shells(shells: Vec<Shell>, kind: AngularKind) -> Self;
    pub fn shells(&self) -> &[Shell];  pub fn kind(&self) -> AngularKind;
    pub fn len(&self) -> usize;        pub fn name(&self) -> &str;
    pub fn at(&self, m: &Molecule) -> Self;     // same shells, new geometry
}
pub fn n_cart(l: u8) -> usize;  pub fn n_sph(l: u8) -> usize;
pub fn cart_to_sph(l: u8) -> &'static [f64];    // n_sph × n_cart, row major, for unit-normalized functions
pub fn cart_scale(l: u8) -> &'static [f64];     // factor per Cartesian function; coefs normalize only xˡ
pub fn available() -> &'static [&'static str];
```

`coefs` give xˡ unit self-overlap. Integral code must multiply every other Cartesian function (xy, xyz, …) by its `cart_scale` factor.

`kind: None` uses the set's convention: Cartesian for 3-21G and the 6-31G family, spherical for all others. `BasisError`: `UnknownBasis { name, available }`, `MissingElement { basis, symbol }`.

Sets to include: STO-3G, 3-21G, 6-31G, 6-31G*, 6-31G**, 6-31+G*, 6-31++G**, 6-311G, 6-311G*, 6-311G**, 6-311++G**, cc-pVDZ, cc-pVTZ, def2-SVP, def2-TZVP, def2-universal-jfit. Accept `6-31G(d)` and `6-31G(d,p)` spellings, case-insensitive.

- [x] **Step 1:** Write `fetch_basis.py`. It downloads `https://www.basissetexchange.org/api/basis/<name>/format/json/?elements=<list>`, asking only for the elements up to Kr that the set has (the server answers 404 if any is missing), and writes `data/<name>.json` unchanged. The slash before `?` matters: without it the server returns a redirect. Percent-encode `*` as `%2A`. Run it and commit the data with a `data/README.md` giving source, date and each set's revision.
- [x] **Step 2: Write the failing tests**

```rust
#[test] fn water_function_counts() // STO-3G 7; 6-31G* 19 Cartesian, 18 spherical; cc-pVTZ 58; def2-TZVP 43
#[test] fn paper_function_counts() // taxol 6-31G** Cartesian 1185; alpha-tocopherol 6-31G* Cartesian 565
#[test] fn contracted_functions_are_normalized() // analytic self-overlap 1 within 1e-12, all sets, s to g, both kinds
#[test] fn cart_to_sph_rows_are_orthonormal()    // C S_cart Cᵀ = I within 1e-13 for l = 0..=4
#[test] fn missing_element_is_named()            // K atom, cc-pVTZ → MissingElement { basis: "cc-pVTZ", symbol: "K" }
#[test] fn unknown_basis_lists_choices()
#[test] fn pople_spellings_are_equal()           // "6-31G(d,p)" and "6-31g**" give identical shells
```

Coverage checked on 2026-12-25: cc-pVDZ and cc-pVTZ lack K. The diffuse 6-31G sets lack K to Kr. 6-311G* lacks Sc to Zn, and 6-311++G** lacks He and Sc to Kr. The error must cover all of these.

- [x] **Step 3:** Run `cargo test -p meta-basis`. Expected: FAIL.
- [x] **Step 4:** Implement. Embed the JSON with `include_bytes!` and parse each set once, on first use.
- [x] **Step 5:** Run `cargo test -p meta-basis`. Expected: pass.
- [x] **Step 6:** Commit: `add basis set library`.

### Task 3: Reference fixtures

**Files:** Create `rust/tools/reference/{Dockerfile,make_fixtures.py,README.md}`, `rust/fixtures/*.json`.

**Interfaces — Produces:** JSON files read by later tests:

| File | Contents |
|---|---|
| `hf.json` | 30 molecules: geometry in bohr, charge, multiplicity, basis, kind, energy, gradient |
| `dft.json` | 10 of them × 5 functionals on an unpruned (99,590) grid: energy and gradient with grid response |
| `grid_water.json`, `grid_oh.json` | PySCF's unpruned (75,302) grids: points and weights |
| `functionals.json` | 60 density points × 5 functionals: ε_xc and first derivatives, unpolarized and polarized |
| `lebedev.json` | Rules with 14, 50, 302 and 590 points |
| `timing.json` | α-tocopherol RHF/6-31G(d) wall time, threads, machine |

The 30 molecules: H, He, H2, H2+, Li, LiH, N2, O2 (triplet), F2, HF, HCl, CO, CO2, H2O, H2S, NH3, PH3, CH4, SiH4, C2H2, C2H4, C2H6, CH3OH, H2CO, HCN, OH, CH3, NO, NH4+, OH−. Spread the basis sets so each non-fitting set appears at least twice. Include H2O with 6-31++G** and one calculation each with K, Fe (as Fe²⁺, multiplicity 5, 3-21G) and Br in HBr. These last three are extra to the 30.

- [x] **Step 1:** Write the script. Pin `pyscf==2.15.1` and `basis_set_exchange==0.12`. Pass each basis to PySCF from Basis Set Exchange NWChem text, so both programs use the same numbers. Use SCF tolerance 1e-12. For DFT, set `grids.prune = None` and `grid_response = True`, with `atom_grid = (75, 302)` for the tables above and `(99, 590)` for `dft.json`.
- [x] **Step 2:** Run it in Docker. Expected: the water and OH rows equal the tables above to 1e-9 hartree.
- [x] **Step 3:** For each UHF case, run PySCF's internal stability check and store the lowest stable solution, so that tests do not depend on which solution a guess finds.
- [x] **Step 4:** Commit: `add reference values`. Open **PR 1**.

---

# PR 2: integrals

### Task 4: Boys function

**Files:** Create `rust/crates/meta-ints/{Cargo.toml,src/lib.rs,src/boys.rs}`. Tests inline.

**Interfaces — Produces:** `pub fn boys(m_max: usize, t: f64, out: &mut [f64])`, filling `out[0..=m_max]` for `m_max <= 17`; and `boys_lanes<const N: usize>(m_max, t: &[f64; N], out: &mut [[f64; N]])`.

Method, already checked in scratch against a library incomplete gamma function:
- **T < 36:** nearest point of a table with spacing 0.1, 8-term Taylor series for the highest order (relative error 1.4e-14), then downward recursion. The table needs orders up to 17 + 7.
- **T ≥ 36:** F₀ = ½√(π/T), then **upward** recursion F_{m+1} = ((2m+1)F_m − e^{−T})/(2T), keeping the exponential (relative error 1.3e-15 for T in 36–200, m ≤ 17). Do not use the pure asymptotic formula for each order: at m = 16 and T = 36 it is wrong by 1e-4.

- [x] **Step 1: Write the failing tests**

```rust
#[test] fn at_zero()             // F_m(0) = 1/(2m+1), epsilon 1e-15
#[test] fn matches_series()      // relative 1e-13 against a plain summed series e^{-T} Σ (2T)^k/((2m+1)(2m+3)…), T in 0..60, m 0..=17
#[test] fn continuous_at_switch()// T = 36 and the double just below agree to 1e-13 relative
#[test] fn huge_argument()       // T = 1e8: finite and positive for m = 0
#[test] fn lanes_match_scalar()  // proptest, exact to 1e-15 relative
```

- [x] **Step 2:** Run `cargo test -p meta-ints boys`. Expected: FAIL.
- [x] **Step 3:** Implement. Build the table once at start-up from the summed series.
- [x] **Step 4:** Run again. Expected: pass.
- [x] **Step 5:** Commit: `add Boys function`.

### Task 5: Independent McMurchie-Davidson integrals

**Files:** Create `rust/crates/meta-ints/src/oracle.rs`, compiled only with feature `oracle`, which test builds enable.

**Interfaces — Produces:** functions returning blocks in the shells' own kind, row major:

```rust
pub fn overlap(a: &Shell, b: &Shell, kind: AngularKind) -> Vec<f64>;       // likewise kinetic
pub fn nuclear(a: &Shell, b: &Shell, kind: AngularKind, charges: &[(f64, [f64; 3])]) -> Vec<f64>;
pub fn eri(a: &Shell, b: &Shell, c: &Shell, d: &Shell, kind: AngularKind) -> Vec<f64>;
```

This code exists to catch errors in the fast code, so it shares nothing with it. It evaluates its own Boys function by the summed series and uses Hermite expansion coefficients, one primitive at a time.

- [x] **Step 1: Write the failing tests**

```rust
#[test] fn ssss_closed_form()   // four s primitives: 2π^{5/2}/(pq√(p+q)) K_ab K_cd F0(T), epsilon 1e-13
#[test] fn eri_symmetries()     // all 8 permutations of random (pd|sf) agree to 1e-12
#[test] fn translation_and_rotation() // Σ over a full spherical block of |(ab|cd)|² unchanged, 1e-11
#[test] fn numerical_overlap()  // d–f overlap against a 3-D trapezoid sum, 1e-8
#[test] fn boys_matches_the_fast_one()  // two methods, T from 0 to 5000, 1e-13 relative
#[test] fn nuclear_closed_form()        // two s primitives, two charges, 1e-13
#[test] fn higher_integrals_follow_from_lower_ones() // d/dA of l against l+1 and l−1, both electrons, 1e-8
#[test] fn kinetic_is_the_laplacian_of_the_overlap() // 1e-7
#[test] fn a_tight_charge_is_a_nucleus() // (ab|cc) with a very tight s against −nuclear, 1e-8
```

- [x] **Step 2:** Run `cargo test -p meta-ints --features oracle oracle`. Expected: FAIL.
- [x] **Step 3:** Implement. **Step 4:** Run again. Expected: pass.
- [x] **Step 5:** Commit: `add independent integral check`.

### Task 6: One-electron integrals

**Files:** Create `rust/crates/meta-ints/src/one_electron.rs`; tests in `tests/one_electron.rs`.

**Interfaces — Produces:** `overlap(&BasisSet) -> Mat<f64>`, `kinetic(&BasisSet) -> Mat<f64>`, `nuclear(&BasisSet, &Molecule) -> Mat<f64>`, `dipole(&BasisSet, origin: [f64; 3]) -> [Mat<f64>; 3]`, `potential_at(&BasisSet, density: MatRef<f64>, points: &[[f64; 3]]) -> Vec<f64>` (electronic part).

- [x] **Step 1: Write the failing tests:** overlap, kinetic and nuclear match `oracle` to 1e-12 (relative above 1) for every shell pair s to g, both kinds; overlap diagonal is 1; `potential_at` a nucleus-free point equals the contraction of `oracle::nuclear` with charge 1; moving the molecule by (3, −2, 5) changes nothing above 1e-11; dipole integrals equal oracle overlaps with the first shell raised by one.
- [x] **Step 2:** Run `cargo test -p meta-ints --test one_electron`. Expected: FAIL.
- [x] **Step 3:** Implement with Obara-Saika recurrences, parallel over shell pairs. **Step 4:** Expected: pass.
- [x] **Step 5:** Commit: `add one-electron integrals`.

### Task 7: Two-electron integrals

**Files:** Create `rust/crates/meta-ints/{build.rs,codegen/**}`, `src/{pair,simd,hgp,rys,engine}.rs`; tests in `tests/eri.rs`; benchmark `benches/eri.rs`.

**Interfaces — Produces:**

```rust
pub struct ShellPairs { /* pairs grouped by class (la ≥ lb) and primitive count; negligible primitive pairs removed */ }
impl ShellPairs { pub fn new(basis: &BasisSet, primitive_cutoff: f64) -> Self;   // default 1e-14
                  pub fn schwarz(&self) -> &[f64];                               // √max|(ab|ab)| per pair
                  pub fn pair(&self, i: usize) -> (usize, usize); pub fn len(&self) -> usize; }
pub struct EriEngine { /* scratch space, one per thread */ }
impl EriEngine {
    pub fn new(basis: &BasisSet) -> Self;
    /// All quartets share one class. `sink` gets each quartet's index in the batch and its block.
    pub fn batch(&mut self, pairs: &ShellPairs, quartets: &[(u32, u32)], sink: &mut dyn FnMut(usize, &[f64]));
}
pub enum SimdLevel { Portable, Avx2, Neon }
pub fn simd_level() -> SimdLevel;      // detected once; METASTUDIO_SIMD=portable overrides
```

**Decisions**
- **Generator:** for each class with all l ≤ 2 (21 classes), it plans the vertical recurrence to the needed (e0|f0) targets, contracts, then applies the horizontal recurrence, and writes straight-line Rust into `OUT_DIR`. Order intermediates to minimize the count computed. The planner takes a maximum l per centre, because Task 12 reuses it with one centre raised to f.
- **SIMD:** kernels are `#[inline(always)]` functions over the numbers in one register, wrapped by `#[target_feature(enable = "avx2,fma")]`, NEON and plain versions, and rerun until four lanes are done. Kernels over `[f64; 4]` took minutes to compile. No closures around vector arithmetic: they are not compiled for the instruction set, and each addition becomes a call. Four quartets of the same class run together. Quartets with fewer primitive pairs are padded with zero prefactors.
- **Rys:** used when any l ≥ 3; up to 9 roots for (gg|gg). Roots and weights in x = t² come from a discretized Stieltjes procedure on 48 Gauss-Legendre points in t, followed by diagonalizing the tridiagonal matrix. For T ≥ 80 use the positive nodes of the 2n-point Gauss-Hermite rule, with x = y²/T and weight w/√T. Checked in scratch: moments correct to 7e-14 for 3, 5, 7 and 9 roots. This takes 1 to 4 µs, so below T = 80 the points come from polynomials fitted to it once, one per unit of T. Powers are raised on all four centres directly; moving them from A to B afterwards lost digits for tight functions on B.
- Transform to spherical functions after contraction, one index at a time.

- [x] **Step 1: Write the failing tests**

```rust
#[test] fn rys_moments()          // Σ w x^m = F_m(T), relative 2e-13, n = 1..=9, m < 2n, T in {0, 1e-8, 0.5, 20, 79.9, 80.1, 1000}
#[test] fn all_sp_d_classes_match_oracle()  // 21 classes, 20 random quartets each, both kinds, |Δ| ≤ 1e-12
#[test] fn f_and_g_classes_match_oracle()   // one representative per class with l ≥ 3 daily; every class under #[ignore]
#[test] fn hgp_and_rys_agree()    // same s–d quartets through both paths, 1e-12
#[test] fn every_simd_level_agrees() // portable against detected, 1e-13
#[test] fn padded_batches()       // batch sizes 1..=9 with mixed primitive counts
#[test] fn shared_centers()       // (aa|aa), (aa|bb), (ab|ab) with A = B: exact zeros in A−B do not divide
#[test] fn tight_second_centers() // the quartet that lost digits, 1e-14
#[test] fn distant_charges()      // 300 bohr apart
#[test] fn water_in_a_real_basis() // every quartet of water/6-31G*, batched by class
#[test] fn shells_in_any_order()  // any order of a and b, ab and cd
#[test] fn schwarz_is_a_bound()   // |(ab|cd)| ≤ Q_ab Q_cd + 1e-14, random quartets
```

Tolerances are absolute up to 1 and relative above. `rys_moments` is a unit test in `rys.rs`. Random quartets use centres within 6 bohr, exponents 0.1 to 50 and one to three primitives, with a fixed seed.

- [x] **Step 2:** Run `cargo test -p meta-ints --test eri`. Expected: FAIL.
- [x] **Step 3:** Implement `ShellPairs` and Rys. Run `rys_moments` and `f_and_g_classes_match_oracle`. Expected: pass. Commit: `add Rys quadrature integrals`.
- [x] **Step 4:** Implement the generator and portable kernels. Run `all_sp_d_classes_match_oracle`. Expected: pass. Commit: `add generated HGP kernels`.
- [x] **Step 5:** Add SIMD wrappers and batching. Run the whole file. Expected: pass. Commit: `run integral kernels in SIMD batches`.
- [x] **Step 6:** Add a criterion benchmark reporting integrals per second for (ss|ss), (ps|ps), (pp|pp), (dp|dp) and (dd|dd), portable and SIMD. Record the figures in the PR. If AVX2 is less than 2 times portable for (pp|pp), profile before continuing.
- [x] **Step 7:** Run `cargo test -p meta-ints --release -- --ignored`. Expected: every class passes. Check that a clean release build of the crate stays under 3 minutes. If it does not, emit fewer, shared functions. Open **PR 2**.

---

# PR 3: Hartree-Fock

### Task 8: Coulomb and exchange builder

**Files:** Create `rust/crates/meta-scf/{Cargo.toml,src/lib.rs,src/jk.rs}`; tests in `tests/jk.rs`.

**Interfaces — Produces:**

```rust
pub struct JkThresholds { pub coulomb: f64, pub exchange: f64 }     // defaults 1e-11, 1e-10
pub struct JkBuilder<'a> { /* basis, pairs, thresholds */ }
impl<'a> JkBuilder<'a> {
    pub fn new(basis: &'a BasisSet, t: JkThresholds) -> Self;
    /// One (J, K) per symmetric density. K is None when exchange is false.
    pub fn build(&self, densities: &[MatRef<f64>], exchange: bool) -> Vec<(Mat<f64>, Option<Mat<f64>>)>;
}
```

J_μν = Σ D_λσ (μν|λσ) and K_μν = Σ D_λσ (μλ|νσ), with no factors of ½.

- [x] **Step 1: Write the failing tests:** J and K equal those from the full `oracle::eri` tensor to 1e-10 for water/6-31G* with a random symmetric density; two densities in one call equal two calls to 1e-13; results with 1 and 8 threads agree to 1e-11; a zero density gives zero; for ten waters 20 bohr apart, screening skips at least 90% of shell quartets while J and K stay within 1e-8 of the unscreened result.
- [x] **Step 2:** Run `cargo test -p meta-scf --test jk`. Expected: FAIL.
- [x] **Step 3:** Implement. Sort pairs by Schwarz value within each class and stop the inner loop early. Screen with Q_ab·Q_cd times the largest relevant density element, separately for J and K. Give rayon tasks of roughly equal estimated cost. Each thread owns its J and K; sum them at the end.
- [x] **Step 4:** Expected: pass. **Step 5:** Commit: `add direct Coulomb and exchange builder`.

### Task 9: Restricted Hartree-Fock

**Files:** Create `rust/crates/meta-scf/src/{orth,diis,guess,scf,method}.rs`; tests in `tests/rhf.rs`.

**Interfaces — Produces:**

```rust
pub enum Reference { Restricted, Unrestricted }
pub struct ScfOptions { pub energy_tol: f64, pub gradient_tol: f64, pub max_iter: usize,       // 1e-8, 1e-6, 100
                        pub diis_size: usize, pub overlap_cutoff: f64, pub full_rebuild_every: usize, // 8, 1e-7, 10
                        pub thresholds: JkThresholds }
pub struct SpinState { pub coefficients: Mat<f64>, pub energies: Vec<f64>, pub occupied: usize, pub density: Mat<f64> }
pub struct ScfResult { pub energy: f64, pub spins: Vec<SpinState>,     // 1 or 2 entries
                       pub iterations: usize, pub dropped_functions: usize, pub s_squared: f64, pub warnings: Vec<String> }
pub fn run_hf(m: &Molecule, basis: &BasisSet, r: Reference, o: &ScfOptions, guess: Option<&[Mat<f64>]>) -> Result<ScfResult, ScfError>;
pub fn sad_density(m: &Molecule, basis: &BasisSet) -> Result<Mat<f64>, ScfError>;    // total density
```

`ScfError`: `NotConverged { iterations, energy_change, gradient }`, `RestrictedNeedsSinglet { multiplicity }`, `TooFewFunctions { functions, electrons }`, `NotFinite { quantity }`, `Unsupported { what }`, and `Basis(BasisError)` for errors passed up. `NotConverged` deliberately carries no total energy.

**Decisions**
- Orthogonalize canonically and drop overlap eigenvalues below `overlap_cutoff`. Record the number dropped and add a warning.
- Orbital gradient: largest element of X†(FDS − SDF)X.
- SAD: a spherically averaged atomic calculation per distinct element, with fractional occupations from the neutral atom's ground-state configuration. Run it in the spherical form of the basis, then convert to Cartesian if needed.
- Incremental Fock: build from the density change, with a full build every 10 iterations and one before declaring convergence.
- If the orbital gradient has not halved in 10 iterations, clear DIIS, apply a 0.3 hartree level shift and 30% damping until it falls below 1e-2, then resume plain DIIS.

- [x] **Step 1: Write the failing tests**

```rust
#[test] fn water_table()        // five RHF rows above, epsilon 1e-7
#[test] fn closed_shell_fixtures() // every Restricted entry in hf.json, 1e-7
#[test] fn moved_and_rotated()  // energy change below 1e-8
#[test] fn incremental_equals_full()  // full_rebuild_every 1 against 10, 1e-8
#[test] fn not_converged_is_an_error() // max_iter 2 → NotConverged
#[test] fn diffuse_near_dependence()  // H12 ring, 1.2 bohr spacing, 6-31++G**: converges, dropped_functions > 0, a warning is present
#[test] fn sad_electron_count()  // trace(DS) equals electron count within 1e-6, for H2O, HBr, K
#[test] fn sad_beats_core_guess() // tocopherol is too slow here; use C2H4/6-31G*: SAD takes no more iterations
#[test] fn supplied_guess_converges_quickly() // converged density as guess → at most 3 iterations
#[test] fn restricted_triplet_is_rejected()
```

If the H12 ring drops nothing at 1e-7, reduce the spacing until its smallest overlap eigenvalue is below the cutoff. The property under test must stay real.

- [x] **Step 2:** Run `cargo test -p meta-scf --test rhf --release`. Expected: FAIL.
- [x] **Step 3:** Implement with a core-Hamiltonian guess; make `water_table` pass. Commit: `add restricted Hartree-Fock`.
- [x] **Step 4:** Add SAD, incremental builds and stall recovery. Expected: whole file passes. Commit: `add SAD guess and SCF recovery`.

### Task 10: Unrestricted Hartree-Fock

**Files:** Modify `scf.rs`, `guess.rs`; tests in `tests/uhf.rs`.

**Interfaces:** same `run_hf` with `Reference::Unrestricted`; two `spins` entries, alpha first. Split the SAD density by electron count for the starting spins. One DIIS space holds both spins' errors together.

- [x] **Step 1: Write the failing tests**

```rust
#[test] fn oh_radical()        // −75.3821418719 within 1e-7; s_squared 0.755341 within 1e-5
#[test] fn open_shell_fixtures()  // every Unrestricted entry in hf.json, 1e-7
#[test] fn singlet_matches_restricted() // water, 1e-8
#[test] fn hydrogen_atom_and_h2_cation() // no beta electrons: fixture energies, s_squared 0.75, no panic
#[test] fn spin_contamination_warns() // warning when s_squared exceeds the exact value by more than 0.1
```

- [x] **Step 2:** Expected: FAIL. **Step 3:** Implement. **Step 4:** Expected: pass. If a fixture converges to a higher solution than PySCF's stable one, improve the starting guess for that case; do not loosen the tolerance.
- [x] **Step 5:** Commit: `add unrestricted Hartree-Fock`.

### Task 11: Speed gate

**Files:** Create `rust/crates/meta-scf/examples/speed_gate.rs`, `rust/tools/reference/speed.sh`, `rust/BENCHMARKS.md`.

**The test:** α-tocopherol, RHF/6-31G(d) Cartesian, 565 functions, 8 threads, SCF tolerance 1e-8, integrals recomputed each iteration, geometry `metastudio/benchmarks/molecules/alpha-tocopherol.sdf`.

- [x] **Step 1:** Write `speed.sh` so both programs run **inside the same Linux container setup** with 8 threads, one after the other. PySCF in Docker against our program on native Windows would not be a fair comparison. Take the median of three runs, and report time per Fock build as well as total time.
- [x] **Step 2:** Run it. Expected: energies agree to 1e-6 hartree. Target: our time ≤ 3 × PySCF's; goal ≤ 2 ×. A first PySCF figure is in the appendix.
- [x] **Step 3:** If over 3 ×, profile and improve in this order: screening counts, batch filling, the most expensive classes, contraction handling, thread balance. Re-run the integral tests after each change.
- [x] **Step 4:** Record machine, versions and results in `BENCHMARKS.md`. Open **PR 3** with the figures. **MTA work does not start until the gate is met or the author accepts another figure.** Gradients and DFT may proceed.

---

# PR 4: Hartree-Fock gradients

### Task 12: Analytic gradients

**Files:** Create `rust/crates/meta-ints/src/deriv.rs`, `rust/crates/meta-scf/src/gradient.rs`; tests in `tests/deriv.rs` and `tests/hf_gradient.rs`.

**Interfaces — Produces:**

```rust
// meta-ints: contracted as formed, one [f64; 3] per atom
pub fn overlap_gradient(b: &BasisSet, w: MatRef<f64>, atoms: usize) -> Vec<[f64; 3]>;   // likewise kinetic_gradient
pub fn nuclear_gradient(b: &BasisSet, m: &Molecule, d: MatRef<f64>) -> Vec<[f64; 3]>;   // includes the operator term
pub trait PairDensity: Sync {
    fn block(&self, a: usize, b: usize, c: usize, d: usize, out: &mut [f64]);           // shell indices
    fn bound(&self, a: usize, b: usize, c: usize, d: usize) -> f64;
}
pub fn eri_gradient(b: &BasisSet, pairs: &ShellPairs, g: &dyn PairDensity, cutoff: f64, atoms: usize) -> Vec<[f64; 3]>;
// meta-scf
pub fn hf_gradient(m: &Molecule, b: &BasisSet, r: &ScfResult) -> Result<Vec<[f64; 3]>, ScfError>;
```

**Decisions**
- A Gaussian's derivative is 2α times the l+1 function minus l times the l−1 function. The 2α factor goes in before contraction.
- Compute three centres; the fourth follows from translation. Reuse the Task 7 generator for s to d functions, which needs one index at f. Use Rys when a function has l = 3, which needs g. If the basis has l = 4, `hf_gradient` returns `Unsupported` stating that gradients support basis functions to f. This affects transition metals in cc-pVTZ.
- Cutoff 1e-12 on the density-weighted bound (first planned as 1e-10, which gave errors of 2e-6 on α-tocopherol).

The Java gradient reuses the x term for y and z. The tests below therefore use molecules in general orientation, with every component checked.

- [x] **Step 1: Write the failing tests**

```rust
#[test] fn one_electron_terms_match_finite_difference()  // each of the three separately, against oracle integrals, 1e-7
#[test] fn eri_gradient_matches_finite_difference()      // random pair density, one molecule each with d and f functions, 1e-7
#[test] fn water_and_oh_table()     // gradient values above, 1e-6
#[test] fn hf_fixture_gradients()   // all of hf.json, 1e-6
#[test] fn h2_along_each_axis()     // same force along x, y and z, 1e-9
#[test] fn rotated_water_finite_difference() // general orientation, RHF and UHF, step 1e-3 bohr central, 1e-6
#[test] fn forces_and_torques_vanish() // sums below 1e-7
#[test] fn g_functions_are_refused()
```

For finite differences, converge the SCF to 1e-11 in energy and 1e-9 in orbital gradient.

- [x] **Step 2:** Run `cargo test -p meta-ints --test deriv` and `cargo test -p meta-scf --test hf_gradient --release`. Expected: FAIL.
- [x] **Step 3:** Implement the one-electron terms. Commit: `add one-electron gradients`.
- [x] **Step 4:** Implement `eri_gradient` and `hf_gradient`. Expected: pass. Commit: `add Hartree-Fock gradients`.
- [x] **Step 5:** Record the gradient time for α-tocopherol beside PySCF's in `BENCHMARKS.md`. Open **PR 4**.

---

# PR 5: density functional theory

### Task 13: Integration grid

**Files:** Create `rust/crates/meta-scf/src/dft/{mod,lebedev,grid}.rs`; tests in `tests/grid.rs`.

**Interfaces — Produces:**

```rust
pub struct GridSpec { pub radial: usize, pub angular: usize, pub prune: bool }
impl GridSpec { pub const DEFAULT: Self; /* 75, 302, true */  pub const FINE: Self; /* 99, 590, true */ }
pub struct Grid { pub points: Vec<[f64; 3]>, pub weights: Vec<f64>, pub owner: Vec<u32> }
impl Grid { pub fn new(m: &Molecule, s: GridSpec) -> Result<Self, ScfError>;
            pub fn from_points(points: Vec<[f64; 3]>, weights: Vec<f64>, owner: Vec<u32>) -> Self;
            /// Derivative of the weights of `range` with respect to every atom.
            pub fn weight_gradient(&self, m: &Molecule, range: Range<usize>) -> Vec<Vec<[f64; 3]>>; }
```

**Decisions:** Treutler-Ahlrichs M4 radial points; Becke partition with three smoothing steps and Treutler-Ahlrichs size adjustment of Bragg-Slater radii, so that unpruned grids equal PySCF's; pruning uses 14 angular points for the inner third of radial shells, 50 up to half, and the full rule beyond. Lebedev tables are stored as Rust constants taken from `fixtures/lebedev.json`. `ScfError` gains `UnsupportedGrid { angular, available }`.

- [x] **Step 1: Write the failing tests:** each Lebedev rule integrates every monomial up to its degree (14 → 5, 50 → 11, 302 → 29, 590 → 41) to 1e-12; ∫ of a normalized Gaussian on each atom of water is 1 within 1e-6; an angular count of 300 is refused, listing the choices; `weight_gradient` matches finite differences to 1e-6, with points moving with their owner; a single atom has zero weight gradient.
- [x] **Step 2:** Run `cargo test -p meta-scf --test grid`. Expected: FAIL. **Step 3:** Implement. **Step 4:** Expected: pass.
- [x] **Step 5:** Commit: `add DFT grid`.

### Task 14: Functionals

**Files:** Create `rust/crates/meta-scf/src/dft/functional.rs`; tests in `tests/functional.rs`.

**Interfaces — Produces:**

```rust
pub enum Functional { Svwn5, Pbe, B3lypVwn5, B3lypVwnRpa, Pbe0 }
impl Functional { pub fn exact_exchange(self) -> f64;  /* 0, 0, 0.20, 0.20, 0.25 */  pub fn needs_gradient(self) -> bool;
                  pub fn parse(name: &str) -> Result<Self, ScfError>; }
pub struct XcInput<'a>  { pub rho: [&'a [f64]; 2], pub sigma: [&'a [f64]; 3] }          // up, down; uu, ud, dd
pub struct XcOutput     { pub energy: Vec<f64>, pub v_rho: [Vec<f64>; 2], pub v_sigma: [Vec<f64>; 3] }  // energy per volume
pub fn evaluate(f: Functional, x: &XcInput) -> XcOutput;
```

`parse` accepts `svwn5`, `pbe`, `pbe0`, `b3lyp5` and `b3lyp-rpa`. Plain `b3lyp` returns an error explaining the two variants: `b3lyp5` (VWN5, the GAMESS convention) and `b3lyp-rpa` (the Gaussian convention). They differ by 0.037 hartree for water. `ScfError` gains `UnknownFunctional { name, hint }`.

- [x] **Step 1: Write the failing tests:** energy and first derivatives equal `functionals.json` to 1e-10 relative; at total density 0.3 and gradient (0.1, 0.05, 0.02), unpolarized, energy per electron is −0.556226330532 (SVWN5), −0.555966709687 (PBE), −0.440980477981 (B3LYP VWN5) and −0.444675743831 (B3LYP VWN-RPA), excluding exact exchange, within 1e-10; derivatives match finite differences; zero density, one empty spin, and density 1e-30 all give finite values; plain `b3lyp` gives the error above.
- [x] **Step 2:** Expected: FAIL. **Step 3:** Implement by hand-derived formulas. Densities below 1e-12 contribute zero. **Step 4:** Expected: pass.
- [x] **Step 5:** Commit: `add exchange-correlation functionals`.

### Task 15: Kohn-Sham energies

**Files:** Create `rust/crates/meta-scf/src/dft/xc.rs`; modify `scf.rs`, `method.rs`; tests in `tests/dft.rs`.

**Interfaces — Produces:**

```rust
pub enum Theory { HartreeFock, Dft { functional: Functional, grid: GridSpec } }
pub fn run_scf(m: &Molecule, b: &BasisSet, t: &Theory, r: Reference, o: &ScfOptions, guess: Option<&[Mat<f64>]>) -> Result<ScfResult, ScfError>;
pub fn run_ks_on_grid(m: &Molecule, b: &BasisSet, f: Functional, g: &Grid, r: Reference, o: &ScfOptions) -> Result<ScfResult, ScfError>;
pub struct XcMatrix { pub energy: f64, pub electrons: f64, pub potentials: Vec<Mat<f64>> }
pub fn xc_matrix(b: &BasisSet, g: &Grid, f: Functional, densities: &[MatRef<f64>]) -> XcMatrix;
```

`run_hf` stays as a thin wrapper over `run_scf`.

- [x] **Step 1: Write the failing tests:** on `grid_water.json`, all five functionals match the table to 1e-6, and on `grid_oh.json` UKS B3LYP(VWN5) gives −75.6899656517 to 1e-6; every `dft.json` energy on our own unpruned (99,590) grid agrees to 1e-7, since the grids are equal; pruning changes water by less than 2e-5; H and H2+ run with B3LYP; integrated electron count within 1e-4 for water, and a warning when the error exceeds 1e-3 per electron; rotating water changes the energy by less than 2e-5.
- [x] **Step 2:** Expected: FAIL.
- [x] **Step 3:** Implement. Process points in spatial blocks of about 128. For each block, keep only shells whose value can exceed 1e-12. Skip exchange integrals when `exact_exchange()` is 0. Parallelize over blocks.
- [x] **Step 4:** Expected: pass. **Step 5:** Commit: `add Kohn-Sham DFT`.

### Task 16: DFT gradients

**Files:** Modify `gradient.rs`, `dft/xc.rs`; tests in `tests/dft_gradient.rs`.

**Interfaces — Produces:** `pub fn gradient(m: &Molecule, b: &BasisSet, t: &Theory, r: &ScfResult) -> Result<Vec<[f64; 3]>, ScfError>`, covering HF and DFT. `hf_gradient` remains.

- [x] **Step 1: Write the failing tests:** all five functionals match finite differences of our own energy to 1e-6 on rotated water with our (75,302) grid, pruned; the same for OH with PBE and B3LYP; `dft.json` gradients on an unpruned (99,590) grid agree to 1e-6; total force below 1e-6; a cc-pVTZ case covers f functions.
- [x] **Step 2:** Expected: FAIL. **Step 3:** Implement, including second derivatives of basis functions for PBE-type functionals and `weight_gradient`. **Step 4:** Expected: pass.
- [x] **Step 5:** Commit: `add DFT gradients`. Open **PR 5**.

---

# PR 6: interfaces

### Task 17: Properties

**Files:** Create `rust/crates/meta-scf/src/properties.rs`; tests in `tests/properties.rs`.

**Interfaces — Produces:** `dipole(m, b, r) -> [f64; 3]` (atomic units), `mulliken_charges(m, b, r) -> Vec<f64>`, `struct CubeGrid { origin: [f64; 3], step: [f64; 3], counts: [usize; 3] }` with `CubeGrid::around(m, spacing, margin)`, `enum Field { Orbital { spin: usize, index: usize }, Density, Potential }`, `evaluate_field(m, b, r, field, &CubeGrid) -> Result<Vec<f64>, ScfError>`, `write_cube(m, &CubeGrid, values, title) -> String`. `ScfError` gains `NoSuchOrbital { spin, index, available }`.

- [x] **Step 1: Write the failing tests:** water/STO-3G dipole 1.533998 D within 1e-4 (1 a.u. = 2.541746 D); charges −0.253146 and 0.126573 within 1e-5; charges sum to the molecular charge; the density cube of water integrates to 10 within 0.05 at 0.1 bohr spacing and 6 bohr margin, `#[ignore]`; the potential far from OH− tends to −1/r within 1% beyond 30 bohr along a direction perpendicular to the dipole; a missing orbital is refused; the cube header has the right atom count and steps.
- [x] **Step 2:** Expected: FAIL. **Step 3:** Implement. **Step 4:** Expected: pass. **Step 5:** Commit: `add properties and cube files`.

### Task 18: Density-fitted Coulomb

**Files:** Create `rust/crates/meta-scf/src/ri.rs`; modify `scf.rs`, `method.rs`; tests in `tests/ri.rs`.

**Interfaces — Produces:** `pub struct RiJ` with `new(b: &BasisSet, aux: &BasisSet) -> Result<Self, ScfError>` and `coulomb(&self, d: MatRef<f64>) -> Mat<f64>`; `ScfOptions` gains `density_fitting: bool`, default `false`. The auxiliary set is `def2-universal-jfit`. Two- and three-index integrals use `EriEngine` with an s shell of exponent 0 and coefficient 1, built through `ShellPairs::single`, as the partner. Gradients with fitting return `ScfError::Unsupported { what }` in this version **(my call)**.

- [x] **Step 1: Write the failing tests:** water and C2H6 PBE/def2-SVP energies differ from exact Coulomb by less than 1e-4 hartree per atom and by more than 0; the result's `warnings` names the approximation; it is off by default; requesting a gradient with it returns `Unsupported`; the exponent-0 partner reproduces an `oracle` three-index value to 1e-12.
- [x] **Step 2:** Expected: FAIL. **Step 3:** Implement. **Step 4:** Expected: pass. **Step 5:** Commit: `add optional density-fitted Coulomb`.

### Task 19: Engine, command line and Python

**Files:** Create `rust/crates/meta-scf/src/engine.rs`, `rust/crates/meta-cli/**`, `rust/crates/meta-py/**`; tests `meta-scf/tests/engine.rs`, `meta-cli/tests/cli.rs`, `meta-py/tests/test_engine.py`.

**Interfaces — Produces:**

```rust
pub struct QmEngine { pub theory: Theory, pub basis: String, pub kind: Option<AngularKind>,
                      pub reference: Option<Reference>,   // None: restricted for singlets, else unrestricted
                      pub options: ScfOptions }
impl EnergyModel for QmEngine { /* … */ }
impl QmEngine { pub fn run(&self, m: &Molecule, need: Need) -> Result<RunRecord, ScfError>; }
#[derive(Serialize, Deserialize)]
pub struct RunRecord { /* atoms, charge, multiplicity, method, functional variant, basis, kind, grid, thresholds,
                          approximations, program version, threads, energy, gradient, iterations, dropped functions,
                          s_squared, dipole, charges, warnings, wall seconds */ }
```

```
metastudio energy   water.xyz --method b3lyp5 --basis "6-31G*" [--charge 0] [--multiplicity 1]
metastudio gradient water.xyz --method hf     --basis cc-pvtz  [--spherical|--cartesian] [--threads 8] [--json out.json]
```

```python
import metastudio as ms
mol = ms.Molecule.from_file("water.xyz")
r = ms.QM(method="hf", basis="6-31g*").gradient(mol)      # r.energy, r.gradient (NumPy, hartree/bohr), r.record (dict)
```

- [x] **Step 1: Write the failing tests:** `QmEngine` through `&dyn EnergyModel` returns the water table's energy and gradient; every `RunRecord` field survives a JSON round trip; the command line prints −75.97474826 for water RHF/6-31G* and exits 0; an unreadable file, unknown basis, plain `b3lyp` and unconverged SCF (`--max-iter 2`) each exit 1 with a one-line message on stderr and no energy on stdout; Python gives the same energy to 1e-9, raises `metastudio.CalculationError` on failure, and releases the GIL while running.
- [x] **Step 2:** Run `cargo test --workspace --release`, then `python -m pip install ./crates/meta-py pytest && python -m pytest crates/meta-py/tests`. Expected: FAIL.
- [x] **Step 3:** Implement. **Step 4:** Expected: pass. Add the Python test to CI on all three platforms.
- [x] **Step 5:** Commit: `add command line and Python package`.

### Task 20: Acceptance and documentation

**Files:** Create `rust/README.md`, `rust/crates/meta-scf/tests/acceptance.rs` (`#[ignore]`); modify the root `README.md` and `rust/BENCHMARKS.md`.

- [ ] **Step 1:** Write `acceptance.rs`, one test per row of spec section 5.6, using the fixtures. It adds no new physics; it proves the table in one command.
- [ ] **Step 2:** Run `cargo test --release` and `cargo test --release -- --ignored` as two jobs, one after the other so they do not compete for cores. Expected: all pass. Record how long the everyday suite takes. If it is over 90 seconds, move the slowest tests to the ignored group.
- [ ] **Step 3:** Re-run the speed gate and record it.
- [ ] **Step 4:** Write `rust/README.md`: build, use, supported methods, accuracy and speed figures as measured, and known limits. In the root `README.md`, add a short section: the Java code is the historical version described in the 2009 paper (https://doi.org/10.1002/jcc.21088) and is kept permanently; `rust/` is the current version. Change nothing else there.
- [ ] **Step 5:** Commit: `document the engine`. Open **PR 6**.

---

## After this plan

The next plan covers the optimizer, then MTA. D3(BJ) dispersion, MP2 and Hessians follow in the order given in spec section 5.1.

## Appendix: first PySCF timing

Measured on 2026-12-25: PySCF 2.15.1 in a Linux container (Docker on Windows) limited to 8 CPUs and 8 threads, Intel i9-13900H, integrals recomputed each time.

| α-tocopherol RHF/6-31G(d), 565 Cartesian functions | Result |
|---|---|
| One full Coulomb and exchange build, three runs | 18.5, 19.6 and 20.9 s |
| SCF, 11 cycles | 237 s |
| Energy at cycle 11 | −1276.98266424 hartree |

This is one run, for orientation only. It reached its five-minute cap after cycle 11, when the energy was changing by 1e-8 hartree, so PySCF had not yet reported convergence and the gradient was not timed. By this figure the 3 × limit is roughly 12 minutes for the SCF and one minute per full build. Task 11 measures both programs again, side by side.

A second run finished, while other builds shared the computer, and is stored in `rust/fixtures/timing.json`: 25.73 s per full build, 283.8 s for the converged SCF, 292.3 s for the gradient, energy −1276.98266424 hartree.
