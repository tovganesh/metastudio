# Geometry Optimizer Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Find minimum-energy geometries with any `EnergyModel`, from Rust, the command line and Python, in about as many steps as an established optimizer.

**Architecture:** A new crate `meta-opt` that depends on `meta-mol` only, so it will drive MTA without change. It turns atom positions into redundant internal coordinates, takes rational-function steps inside a trust radius, and learns the curvature by BFGS from a simple model Hessian. Its whole state is the list of steps taken: resuming, and rebuilding coordinates, both replay that list.

**Tech Stack:** Rust 1.98 (edition 2024), faer 0.24, serde/serde_json 1, thiserror 2; dev only: approx 0.7. PySCF 2.15.1 and geomeTRIC 1.1.1 only to make the reference file.

**Spec:** `metastudio/docs/superpowers/specs/2026-12-25-metastudio-rust-design.md`, sections 4 and 7.

Paths are relative to the git root. Items marked **(my call)** are Claude's choices.

## Global Constraints

- **PRs only.** Nothing is pushed to `master`. Each milestone is one branch and one pull request. The author approves; nobody merges or enables auto-merge without the author's word.
- **The Java code is permanent.** Never remove, move or edit it. All Rust goes in `rust/`.
- **No paper PDFs in the repository.** Cite by DOI.
- `meta-opt` depends on `meta-mol`, never on the engine crates. Tests may use `meta-scf`.
- The optimizer is our own code. geomeTRIC is a reference to compare with, not a source to copy.
- Units inside the library are bohr, radian and hartree. Files and the user interface use ångström. 1 bohr = 0.529177210903 Å.
- Default convergence: largest gradient component 4.5e-4 and RMS 3e-4 hartree/bohr; largest step component 1.8e-3 and RMS 1.2e-3 bohr. All four must hold.
- An optimization that does not converge returns an error, never a "best so far" that looks like a result. The steps taken stay in the history file.
- Invalid input returns an error saying what to change. Library code does not panic on user input.
- Coordinates of test molecules come from a public dataset, with the source recorded.
- The everyday test suite stays at about a minute in all; this plan may add 10 s. Longer tests are `#[ignore]`.
- Run commands from `rust/`. Commit messages and PR descriptions carry no AI attribution lines.

## Review Focus

Most likely first. Each has a test in the task named.

1. **A nearly linear chain**, such as 2-butyne with one bend at 173.7° and the next at 175.3°: optimizes normally. The first prototype threw atoms 1,400 bohr away. (Tasks 2 and 4)
2. **The energy fails at a trial geometry**, such as an SCF that does not converge: a shorter step is tried; if that fails too, the error names the step and gives the reason. (Task 4)
3. **A symmetric start**, such as flat urea: symmetry can hold an optimizer at a point that is not a minimum. The documentation says so, and the comparison starts from nudged geometries. (Tasks 5 and 8)
4. **A run stopped in the middle of writing a step**: resuming ignores the incomplete last line and repeats only that step. (Task 6)
5. **Resuming with another molecule, charge, method or basis set**: refused, naming the difference. (Tasks 6 and 7)

## What was tried first

A throwaway Python version of this design ran on this engine at HF/6-31G(d), against geomeTRIC 1.1.1 on the same surface with the same four limits. The 36 starts were 28 PubChem structures, clusters, ions, a radical and a bent HCN, with every coordinate moved at random by up to 0.05 Å.

| Energy and gradient evaluations | Prototype | geomeTRIC |
|---|---|---|
| All 36 | 391 | 498 |
| Without the methyl radical, where geomeTRIC needed 87 and the prototype 5 | 386 | 411 |
| Worst cases for the prototype: CO2; CO2 with water | 7; 20 | 4; 12 |

Energies agreed within 4e-7 hartree everywhere. What it settled:

- **Rational-function steps**, not plain Newton steps. They were similar overall (230 against 248 evaluations on 29 un-nudged starts), but the only variant that left flat urea by luck was the Newton one, in 24 evaluations.
- **Rigid motion is projected out** of the coordinates of a single molecule. Otherwise linear-bend coordinates pick up rotation and give nearly singular directions.
- **A move is checked** before the energy is computed. The conversion to Cartesian can diverge and still look converged.
- **Bends above 165° count as linear.** With 175° the twist of 2-butyne had no coordinate.
- **Distances of hydrogen bonds are not needed.** The five clusters took 118 evaluations without them and 126 with. The table above was made with them.
- **Flat urea is not a minimum.** geomeTRIC and one prototype stopped there; the true minimum is 2.5e-3 hartree lower.
- **Starting each SCF from the last density** saves 14 to 71% of its time in five single tests, with the energy unchanged to 2e-11 hartree.

## Conventions every task relies on (my call)

- **Matrices:** `faer::Mat<f64>`. A geometry is `&[[f64; 3]]`; as a vector its order is x, y, z of atom 0, then atom 1.
- **B** is the matrix of ∂q/∂x, one row per coordinate. **B⁺** is its pseudo-inverse, leaving out singular values below 1e-4 of the largest.
- **Internal gradient:** g_q = (B⁺)ᵀ g_x.
- **RMS** is over components, not atoms.
- **A step** means one evaluation of energy and gradient; the starting geometry is step 1.

## Milestones

| PR | Branch | Tasks | What the author can check |
|---|---|---|---|
| 0 | `docs/optimizer-plan` | none | This plan |
| 1 | `opt/optimizer` | 1–5 | Same minima as geomeTRIC in at most 1.5 times the steps |
| 2 | `opt/interfaces` | 6–8 | `metastudio optimize`, resuming, Python, α-tocopherol |

## File structure

| File | Responsibility |
|---|---|
| `rust/crates/meta-opt/src/primitive.rs` | One coordinate: value and derivatives |
| `rust/crates/meta-opt/src/coords.rs` | Choosing coordinates for a molecule; B; moving atoms |
| `rust/crates/meta-opt/src/hessian.rs` | Model Hessian, BFGS update |
| `rust/crates/meta-opt/src/step.rs` | Rational-function step, trust radius |
| `rust/crates/meta-opt/src/optimizer.rs` | The loop, convergence, recovery |
| `rust/crates/meta-opt/src/history.rs` | Saving and reading steps |
| `rust/crates/meta-opt/src/error.rs`, `lib.rs` | `OptError`; public names |

---

### Task 1: Internal coordinates and their derivatives

**Files:** Create `rust/crates/meta-opt/{Cargo.toml,src/lib.rs,src/primitive.rs}`; add `meta-opt` to the workspace dependencies in `rust/Cargo.toml`. Tests inside `primitive.rs`, because the type is private.

**Interfaces — Produces:** `pub(crate) enum Primitive` with `value(&self, x: &[[f64; 3]]) -> f64`, `derivatives(&self, x) -> Vec<(usize, [f64; 3])>` (atom and ∂q/∂position) and `difference(&self, a: f64, b: f64) -> f64` (a − b, taken into (−π, π] for torsions):

| Variant | Value |
|---|---|
| `Distance { i, j }` | \|x_i − x_j\| |
| `Angle { i, j, k }` | Angle at j |
| `LinearBend { i, j, k, axis }` | (unit(x_i − x_j) + unit(x_k − x_j)) · axis, with a fixed unit axis |
| `Torsion { i, j, k, l }` | Signed dihedral angle by `atan2`; j and k need not be bonded |
| `OutOfPlane { center, a, b, c }` | Height of the center over the mean of its three neighbours, along the unit normal of their plane, divided by the mean bond length |
| `Translation { atoms, axis: usize }` | Mean of that Cartesian component |
| `Rotation { atoms, reference, axis: usize, scale }` | Component of the rotation vector from the reference to the present positions, times scale |
| `Direction { first, last, axis, scale }` | unit(x_last − x_first) · axis, times scale; the rotation of a linear fragment |

- [ ] **Step 1: Write the failing tests**

  - `values_are_right`: distance 2 for atoms at 0 and 2 on z; angle π/2; torsions of +60° and −60° built from coordinates keep their signs; out-of-plane is 0 for flat CH3 and changes sign when the center passes through the plane; rotating a water molecule by 0.3 rad about z gives a rotation vector (0, 0, 0.3) within 1e-12, and by 1e-9 rad gives 1e-9 without `NaN`.
  - `derivatives_equal_finite_differences`: for every variant at 20 geometries from a fixed seed, central differences with 1e-5 bohr agree within 1e-8. Include an angle at 170°, a torsion at 179.99°, and a rotation at exactly the reference.
  - `torsion_differences_wrap`: `difference(3.1, -3.1)` is 6.2 − 2π within 1e-12.

- [ ] **Step 2:** Run `cargo test --release -p meta-opt`. Expected: FAIL, nothing implemented.

- [ ] **Step 3: Implement.** Derivatives are analytic. For `Rotation`, build the 4×4 quaternion matrix F of Coutsias et al. (doi:10.1002/jcc.20110) from the centered positions. With q its eigenvector of the largest eigenvalue λ₀, chosen with q₀ ≥ 0, the rotation vector is 2·atan2(|q⃗|, q₀)·q⃗/|q⃗|, and dq = Σ_k v_k (v_kᵀ dF q)/(λ₀ − λ_k) over the other eigenvectors. Below |q⃗| = 1e-6 use the limit 2q⃗.

- [ ] **Step 4:** Run the tests. Expected: pass.
- [ ] **Step 5:** Commit: `add internal coordinates`.

### Task 2: Choosing coordinates and moving atoms

**Files:** Create `src/coords.rs`; tests inside it. Geometries for tests: `tests/geometries/*.xyz`, from the PubChem records named in Task 5.

**Interfaces:**
- Consumes: `Primitive`; `Element::covalent_radius`.
- Produces: `pub(crate) struct Coordinates` with
  - `new(m: &Molecule) -> Self` and `cartesian(m: &Molecule) -> Self`,
  - `values(&self, x) -> Vec<f64>`, `difference(&self, a: &[f64], b: &[f64]) -> Vec<f64>`,
  - `b_matrix(&self, x) -> Mat<f64>`,
  - `is_complete(&self, x) -> bool`, `is_stale(&self, x) -> bool`,
  - `move_by(&self, x, dq: &[f64]) -> Option<Vec<[f64; 3]>>`,
  - `primitives(&self) -> &[Primitive]`; `is_cartesian(&self) -> bool`.

Rules:

- **Bonded:** closer than 1.3 times the sum of the covalent radii. Bonds listed in a file are not used, because XYZ files have none and the same molecule must optimize the same way from both.
- **Angles** at every atom between two bonded neighbours. Above **165°**: two `LinearBend`s along perpendicular axes, both perpendicular to x_k − x_i.
- **Torsions** about every bond. Where the chain is linear, the torsion reaches across to the next atoms that are not, as from methyl to methyl in 2-butyne. None if i-j-k or j-k-l is linear.
- **OutOfPlane** at every atom with exactly three bonded neighbours.
- **More than one fragment:** every fragment also gets three `Translation`s, and three `Rotation`s scaled by its radius of gyration. A linear fragment gets two `Direction`s instead, a single atom none. (Wang and Song, doi:10.1063/1.4952956)
- **One fragment:** `b_matrix` projects out rigid translation and rotation at the present geometry.
- **Complete** means that B has rank 3N − 6 for one fragment, 3N − 5 if linear, and 3N for several.
- **Stale** means that an ordinary angle, or one inside a torsion, has passed 175°, that a linear bend has come below 155°, or that a `Rotation` has turned by more than 2 rad.
- **`move_by`** repeats x ← x + B⁺(dq − (q(x) − q(x₀))) until the RMS change is below 1e-7 bohr, at most 25 times. It returns `None` if any atom ends up more than 1 bohr away, a change more than doubles, or the last change is above 1e-4.

- [ ] **Step 1: Write the failing tests**

  - `coordinate_sets_are_complete`: water, ammonia, planar CH3, formaldehyde, CO2, HCN, acetylene, propyne, 2-butyne, benzene, norbornane, water dimer, HF dimer, CO2 with water, neon with water.
  - `butyne_with_bends_on_both_sides_of_175_is_complete`: bends of 173.7° and 175.3°, rank 24.
  - `rigid_motion_changes_nothing`: for a single molecule, B times any of the six rigid motions is below 1e-10, also with linear bends.
  - `moves_arrive`: ethanol moved by 0.1 in one torsion arrives within 1e-6 in every coordinate that can be reached (compare after projecting with B B⁺).
  - `impossible_moves_are_refused`: a step of 50 along one bond of water returns `None`.
  - `both_file_formats_agree`: ethanol from SDF and from XYZ gives the same primitives.

- [ ] **Step 2:** Run `cargo test --release -p meta-opt coords`. Expected: FAIL.
- [ ] **Step 3:** Implement. Use faer's SVD for B⁺ and the rank.
- [ ] **Step 4:** Expected: pass.
- [ ] **Step 5:** Commit: `add coordinate selection and moves`.

### Task 3: Model Hessian and trust-radius step

**Files:** Create `src/hessian.rs`, `src/step.rs`; tests inside them.

**Interfaces:**
- Consumes: `Coordinates`.
- Produces: `model_hessian(m: &Molecule, c: &Coordinates) -> Mat<f64>`; `update(h: &mut Mat<f64>, dq: &[f64], dg: &[f64])`; `struct Proposal { dq: Vec<f64>, length: f64, predicted: f64 }`; `propose(h, b, gradient_q, trust: f64) -> Proposal`; `next_trust(trust, length, actual: f64, predicted: f64, largest: f64) -> f64`.

- **Model Hessian** (after Swart and Bickelhaupt, doi:10.1002/qua.21049): diagonal, with ρ_ij = exp(1 − r_ij/(R_i + R_j)) and R the covalent radii. Distance 0.35 ρ; angle and linear bend 0.15 ρρ; torsion 0.005 ρρρ, over the pairs i-j, j-k, k-l; out-of-plane, translation, rotation and direction 0.05. In Cartesian coordinates: Bᵀ h B from the internal set, plus 0.05 on the diagonal.
- **`update`** is BFGS with Powell's damping: if dqᵀdg < 0.2 dqᵀH dq, mix H dq into dg until it equals that. H stays positive definite.
- **`propose`** works in the space spanned by the columns of B B⁺ with eigenvalue 1. It takes the rational-function step (Banerjee et al., doi:10.1021/j100247a015), −(H − λ)⁻¹g with λ the lowest eigenvalue of the matrix [[H, g], [gᵀ, 0]]. If this is longer than the trust radius, lower λ by bisection until the length matches.
- **`next_trust`**: ratio = actual/predicted. Below 0.25: a quarter of the step length, at least 1e-3. Above 0.75 with a step longer than 0.8 of the radius: double, up to `largest`. Energy changes under 1e-7 hartree are noise and leave it as it is.

- [ ] **Step 1: Write the failing tests**

  - `updated_hessian_reproduces_the_last_step`: H dq = dg within 1e-10 when no damping applies.
  - `updated_hessian_stays_positive`: 50 updates from a fixed seed, some with negative curvature.
  - `steps_respect_the_trust_radius`: length equals the radius within 1e-6 when limited.
  - `steps_go_downhill`: `predicted` < 0 for any nonzero gradient, also with an indefinite H.
  - `trust_follows_the_ratio`: one case for each rule above.
  - `model_hessian_has_known_values`: H2 at 1.4 bohr gives 0.35·exp(1 − 1.4/(R+R)), with R from `Element`.

- [ ] **Step 2:** Expected: FAIL. **Step 3:** Implement. **Step 4:** Expected: pass.
- [ ] **Step 5:** Commit: `add model Hessian and trust-radius step`.

### Task 4: The optimizer

**Files:** Create `src/optimizer.rs`, `src/error.rs`; modify `rust/crates/meta-mol/src/model.rs`, and `engine.rs` in `meta-scf` for the new field. Test: `rust/crates/meta-opt/tests/optimizer.rs`, with `meta-scf` as a dev-dependency.

**Interfaces — Produces:**

```rust
// meta-mol
pub struct Evaluation { /* as before */ pub surface: u64 }
// Energies with different `surface` numbers must not be compared. The engine always gives 0;
// MTA will change it when it fragments anew.

// meta-opt
pub struct Limits { pub max_gradient: f64, pub rms_gradient: f64, pub max_step: f64, pub rms_step: f64 }
pub struct OptOptions { pub limits: Limits, pub trust: f64, pub largest_trust: f64, pub max_steps: usize }
// Defaults: the four limits above, 0.3, 1.0, 100.

#[derive(Serialize, Deserialize, Clone)]
pub struct Step { pub positions: Vec<[f64; 3]>, pub energy: f64, pub gradient: Vec<[f64; 3]>, pub surface: u64 }

pub struct Progress<'a> { pub number: usize, pub step: &'a Step, pub max_gradient: f64,
    pub rms_gradient: f64, pub max_step: f64, pub rms_step: f64, pub converged: bool }

pub struct Optimized { pub molecule: Molecule, pub energy: f64, pub gradient: Vec<[f64; 3]>,
    pub steps: usize, pub warnings: Vec<String> }

/// `earlier` are the steps of a run to continue. `watch` sees every new step and can stop the run.
pub fn optimize(m: &Molecule, model: &dyn EnergyModel, o: &OptOptions, earlier: Vec<Step>,
    watch: &mut dyn FnMut(&Progress) -> ControlFlow<String>) -> Result<Optimized, OptError>;
```

`OptError`: `NotConverged { steps, max_gradient }`, `Energy { step, source: ModelError }`, `NoGradient`, `Stopped { step, reason }`, `BadOptions(String)`, `Mismatch(String)`.

The loop, from the best geometry so far:

1. Rebuild the coordinates if they are stale, and replay the steps through `update` to get H again. Skip pairs of steps with different `surface`.
2. Propose a step and convert it. If `move_by` refuses, halve the radius. After 5 refusals in a row, rebuild; after 5 more, change to Cartesian coordinates and add a warning; after 5 more, stop with `NotConverged`.
3. **Converged** if the gradient at this geometry and the proposed step both meet their limits. The proposed step is not taken, so a start that is already a minimum costs one evaluation.
4. Evaluate. If the model fails, halve the radius and try again, up to 3 times in a row; then return `Energy`. A failure at the first geometry returns at once.
5. Update H and the radius. The new geometry becomes the best if its energy is not higher by more than 1e-7 hartree, or if its `surface` is new. Otherwise continue from the previous best with what was learned.

If `is_complete` is false at the start, use Cartesian coordinates from the beginning. A single atom returns after one evaluation.

- [ ] **Step 1: Write the failing tests.** Model potentials are small structs in the test file that implement `EnergyModel`; HF/STO-3G is used where a molecule is named.

  - `water_reaches_its_minimum`: from 1.1 Å and 95°, the energy equals −74.9659 hartree within 1e-4; starting again from the result takes 1 evaluation.
  - `butyne_with_nearly_linear_bends_converges`: the case of Review Focus 1, at most 14 evaluations.
  - `bent_hcn_becomes_linear`: from 150°, ends above 179.5° in at most 14 evaluations (the prototype took 7).
  - `linear_chain_can_bend`: a model potential with its minimum at 120° for three atoms that start at 179° ends within 0.1° of 120°.
  - `separate_molecules_converge`: water dimer; CO2 with water; neon with water, where only convergence is required.
  - `atom_is_done_at_once` (He) and `diatomic_converges` (N2).
  - `failed_energies_shorten_the_step`: a model that fails once on its 3rd call converges; one that fails always from the 3rd call on returns `Energy { step: 3, .. }` with its message; one that fails on the 1st call is called once.
  - `gradient_missing_is_an_error`: a model that returns `None` gives `NoGradient`.
  - `surfaces_are_not_compared`: a harmonic model whose energy jumps up by 1e-3 with a new `surface` at step 4 converges in no more than 2 evaluations over the same model without the jump.
  - `too_few_steps_is_an_error`: `max_steps: 2` gives `NotConverged`.
  - `watch_can_stop`: `Stopped` with the reason given.
  - `bad_options_are_refused`: zero, negative or `NaN` limits and radii; `max_steps: 0`.
  - `continuing_equals_not_stopping`: 4 steps, then the rest from `earlier`, gives the same energy within 1e-9 and the same number of evaluations in all. (A model potential, so that the energies repeat exactly.)
  - `rigid_motion_does_not_matter`: ethanol rotated and moved takes the same number of evaluations, and gives the same energy within 1e-8.

- [ ] **Step 2:** Run `cargo test --release -p meta-opt --test optimizer`. Expected: FAIL. If PySCF gives another energy than −74.9659 for the water minimum, correct the test before implementing.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the tests of the whole workspace. Expected: pass, with no more than 10 s added.
- [ ] **Step 5:** Commit: `add the geometry optimizer`.

### Task 5: Comparison with geomeTRIC, and PR 1

**Files:** Modify `rust/tools/reference/{Dockerfile,make_fixtures.py,README.md}`; create `rust/fixtures/opt.json` and `rust/crates/meta-opt/tests/acceptance.rs`.

**Interfaces — Produces:** `opt.json`, for each molecule: name, source, symbols, charge, multiplicity, start and final positions in bohr, geomeTRIC's number of evaluations, final energy, lowest vibrational eigenvalue.

The 36 molecules, at HF/6-31G(d):

- PubChem 3D conformers (CID): water 962, ammonia 222, hydrogen peroxide 784, methanol 887, ethanol 702, acetic acid 176, formic acid 284, formamide 713, acetone 180, butane 7843, acetylene 6326, propyne 6335, 2-butyne 10419, acetonitrile 6342, ketene 10038, cyclopropane 6351, benzene 241, furan 8029, glycine 750, alanine 5950, methylamine 6329, methanethiol 878, urea 1176, norbornane 9233, ethylene glycol 174, carbon dioxide 280, hydrogen cyanide 768, phosphoric acid 1004.
- Written in the script: water dimer and trimer, HF dimer, CO2 with water, neon with water, H3O⁺, CH3 radical, bent HCN.
- **Every start is nudged:** each coordinate moves by a uniform random amount up to 0.05 Å from a fixed seed. Without this, flat urea stays flat.

- [ ] **Step 1:** Add `geometric==1.1.1` to the Dockerfile and an `opt` command to the script. It uses PySCF for energies, and the four limits of this plan converted to geomeTRIC's units (its step limits are in ångström, and it looks at the step just taken). It stops if a final geometry has a vibrational eigenvalue below −1e-4 hartree/bohr², because then it is not a minimum. If one does, change that molecule's seed, not the check.
- [ ] **Step 2:** Make `opt.json`. In the trial this took about 4 minutes on 14 processors, without the vibrations.
- [ ] **Step 3: Write the acceptance test** `same_minima_as_geometric`, `#[ignore]`:

  - every energy within 2e-6 hartree of the reference;
  - every bond length within 0.001 Å and, for single molecules, every bond angle within 0.3°. Between separate molecules, energies only: those surfaces are too flat to compare distances;
  - neon with water: convergence only. Hartree-Fock hardly binds it;
  - **total evaluations at most 1.5 times geomeTRIC's, leaving out the methyl radical**, which would flatter us;
  - no single molecule above twice geomeTRIC's number, so that an average cannot hide a bad case. The trial's worst was 1.75.

  The test prints both counts for every molecule.

- [ ] **Step 4:** Add the everyday test `small_molecules_match`: water, ammonia, methanol, HCN, formamide and water dimer from `opt.json`, with the same rules.
- [ ] **Step 5:** Run `cargo test --release -p meta-opt -- --include-ignored`. Expected: pass. If the count fails, look at the steps of the worst molecule before touching any constant, and never tune on a single molecule.
- [ ] **Step 6:** Put the table of counts in `rust/BENCHMARKS.md`.
- [ ] **Step 7:** Break the code on purpose in a scratch copy (the sign of a torsion, the damping, the projection of rigid motion, the check of a move, the halving after a failure) and confirm that a test notices each. Strengthen tests that do not.
- [ ] **Step 8:** Commit: `compare the optimizer with geomeTRIC`. Open **PR 1**.

### Task 6: Saving, resuming, and reusing the density

**Files:** Create `rust/crates/meta-opt/src/history.rs`, test `tests/history.rs`; modify `rust/crates/meta-scf/src/engine.rs`, test `tests/engine.rs`.

**Interfaces — Produces:**

```rust
// meta-opt
pub struct Header { pub program: String, pub version: String, pub model: String,
    pub symbols: Vec<String>, pub charge: i32, pub multiplicity: u32 }
impl Header { pub fn new(m: &Molecule, model: &str) -> Self; }
pub struct History { /* an open file */ }
impl History {
    pub fn create(path: &Path, h: &Header) -> Result<Self, OptError>;             // refuses an existing file
    pub fn resume(path: &Path, h: &Header) -> Result<(Self, Vec<Step>), OptError>;
    pub fn append(&mut self, s: &Step) -> Result<(), OptError>;                    // flushed at once
}
// OptError gains File { path, message }

// meta-scf
impl QmEngine {
    pub fn label(&self) -> String;                    // every setting that changes the energy
    pub fn reusing_density(self) -> ReusingEngine;    // an EnergyModel
}
```

- **The file** is JSON Lines: the header, then one `Step` per line, in atomic units. `resume` ignores a last line without a line end and removes it before appending. Any other line it cannot read is an error with its number.
- **`resume` compares** model, symbols, charge and multiplicity, and returns `Mismatch` naming what differs. A different program version is allowed.
- **`ReusingEngine`** keeps the last converged densities behind a `Mutex` and passes them to `run_scf` if the atoms' elements, charge and multiplicity are the same. If the SCF fails with them, it runs once more from the usual start. It also keeps the last `RunRecord`: `last_record() -> Option<RunRecord>`.

- [ ] **Step 1: Write the failing tests**

  - `steps_survive_the_file`: all numbers identical after writing and reading.
  - `cut_off_last_line_is_dropped`; `damaged_line_is_named`; `existing_file_is_not_overwritten`.
  - `other_calculations_are_refused`: a changed method, basis, grid, charge and atom each give `Mismatch` with that word in the message.
  - `resumed_run_finishes`: ethanol HF/STO-3G stopped after 3 steps and resumed ends within 1e-7 hartree of the run that was not stopped.
  - `density_reuse_keeps_the_energy`: water, OH radical and PBE water, moved by 0.05 bohr: within 1e-8 hartree of a fresh run, in fewer iterations for water.
  - `bad_density_is_not_fatal`: after a calculation on one geometry, a very different one of the same molecule still gives the fresh energy within 1e-7.

- [ ] **Step 2:** Expected: FAIL. **Step 3:** Implement. **Step 4:** Expected: pass.
- [ ] **Step 5:** Commit: `save and resume optimizations`.

### Task 7: Command line and Python

**Files:** Modify `rust/crates/meta-cli/src/main.rs`, `rust/crates/meta-py/src/lib.rs`, `rust/crates/meta-mol/src/io/xyz.rs`; tests in the existing `tests/cli.rs` and `tests/test_engine.py`.

**Interfaces — Produces:**

```
metastudio optimize ethanol.xyz --method hf --basis "6-31G*" [all options of gradient]
    --out FILE       final geometry          [default: ethanol-opt.xyz, beside the input]
    --history FILE   every step              [default: ethanol-opt.jsonl, beside the input]
    --resume         continue from the history file
    --max-steps N    [default: 100]

Step        Energy      change   gradient max/rms      step max/rms
   1   -154.07336012             2.24e-2  8.10e-3    1.31e-1  4.02e-2
```

```python
r = ms.QM("hf", "6-31g*").optimize(mol, history=None, resume=False, max_steps=100)
r.molecule, r.energy, r.steps, r.record    # record: the engine's, for the final geometry
r.molecule.positions, r.molecule.symbols   # NumPy array in ångström; list
r.molecule.to_file("out.xyz")
```

- The table is printed step by step. The end of the output is that of `gradient` for the final geometry, preceded by the number of steps and the files written. `--json` writes that record.
- The final XYZ file has the energy, method and basis in its comment line.
- `--out` and `--history` never overwrite: an existing file is an error before anything is computed, which names the file and, for the history, suggests `--resume`.
- `--density-fitting` is refused before anything is computed, as for `gradient`.
- `to_file` writes XYZ only and refuses other endings.

- [ ] **Step 1: Write the failing tests**

  - Command line, water HF/STO-3G: exit 0; the XYZ file reads back to the energy printed, within 1e-7; the history has as many steps as the table; a second run is refused and leaves both files unchanged.
  - `--max-steps 2`: exit 1, a message that suggests `--resume`; with `--resume` it finishes, and the numbering of steps goes on.
  - `--resume` with another basis: exit 1, naming the basis.
  - `--density-fitting`: exit 1 and no files written.
  - Python: the energy equals the command line's within 1e-8; `positions` has shape (3, 3); `CalculationError` for `max_steps=2`; a resumed run finishes.

- [ ] **Step 2:** Expected: FAIL. **Step 3:** Implement. **Step 4:** Run the workspace and Python tests. Expected: pass.
- [ ] **Step 5:** Commit: `add optimization to the command line and Python`.

### Task 8: A large molecule, documentation, and PR 2

**Files:** Modify `rust/README.md`, `rust/BENCHMARKS.md`, this plan's checkboxes.

- [ ] **Step 1:** Optimize α-tocopherol from `metastudio/benchmarks/molecules/alpha-tocopherol.sdf` at HF/STO-3G with `metastudio optimize`, in the background. Record evaluations, time, first and last energy, and the time in the optimizer itself, which must be under 5% of the whole. Stop it once with half the steps done and resume it, to try that at full size.
- [ ] **Step 2:** Put the figures in `rust/BENCHMARKS.md`, with the number of runs and the machine. If it takes more than 150 evaluations, find out why before opening the PR; this is the molecule MTA will be judged on.
- [ ] **Step 3:** Update `rust/README.md`: usage, resuming, the comparison with geomeTRIC, `meta-opt` in the table of crates. Known limits to add:
  - It finds a minimum near the start, not the lowest one.
  - A symmetric start can end at a point that is not a minimum, as flat urea does. Nudge the atoms if in doubt; checking needs second derivatives, which come later.
  - No constraints, transition states or periodic systems.
- [ ] **Step 4:** Run everything: workspace tests, ignored tests, portable SIMD, Python, `cargo fmt --check`, clippy with `-D warnings`. Expected: pass.
- [ ] **Step 5:** Commit: `document the optimizer`. Open **PR 2**.

---

## Not in this plan

- **MTA-specific behaviour.** `surface` is the only provision for refragmenting. Supplying an MTA Hessian comes with MTA.
- **Hessians and frequencies**, and with them a check that a result is a true minimum (design section 5.1).
- **Gradients with density fitting.** They would make PBE optimizations much faster, and are worth a plan of their own.
- **The extra SCF iterations of PBE** with exact Coulomb (23 instead of 15 for α-tocopherol). Every step of a PBE optimization pays for them, so this small fix is best made before or beside PR 2.

## After this plan

The next plan covers MTA. The optimizer is then used with it as it is, and design section 6.10 item 4 is its test: MTA and full optimizations of α-tocopherol from the same start reach the same minimum.
