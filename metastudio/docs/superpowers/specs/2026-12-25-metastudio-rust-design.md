# MeTA Studio in Rust: design

Status: approved 2026-12-25

Items marked **(my call)** were chosen by Claude, not by the author. Change any of them.

## 1. Intent

MeTA Studio was written as a one-stop, programmable IDE for computational chemists, with an emphasis on large molecules [3]. This project rebuilds it in Rust with its own quantum engine, so that one tool can build a molecule, compute it, fragment it, optimize it and show the result.

It also opens a research question: can a trained model choose Molecular Tailoring Approach (MTA) fragments that are better in speed and accuracy than rule-based ones?

### Goals

1. A Hartree-Fock and DFT engine written from the ground up, using modern two-electron integral methods.
2. Automated MTA: fragmentation, energy, gradient and geometry optimization.
3. A desktop application for visualization, fragmentation and job tracking, scriptable throughout.
4. A learned fragmenter (hybrid scorer) that can be compared fairly with the rule-based one.

### Non-goals for the first version

- Peer-to-peer chat and federation, the chemistry notebook, the workbook, and the bundled renderers.
- Force fields and semi-empirical methods.
- Periodic systems, relativistic methods, and coupled cluster.
- GPU integrals. The integral interface must not rule them out.

### What would make this a failure

- Energies or gradients that are wrong without anyone noticing.
- A fragmenter that returns a plausible number from an invalid fragmentation.
- An engine so slow that MTA only looks good next to our own full calculation.
- A learned fragmenter reported as a success without beating simple baselines.

## 2. Where we start from

The Java science code was compiled and run on 2026-12-25.

| Part | Finding | Consequence |
|---|---|---|
| HF, MP2 energy | Water/STO-3G within about 1 microhartree of reference values; closed shell only | Usable as a cross-check for small cases |
| HF gradient | Wrong for H2, `NaN` for water. The y and z two-electron terms reuse the x term | Do not port |
| Two-electron integrals | One basis function at a time. Water/cc-pVTZ did not finish in 55 s. Rys is a stub | Replace |
| DFT | Absent | New |
| Automated fragmentation | Stub: creates no fragments | Build from the papers |
| Fragment signs | Wrong in 28 of 180 random sets of 5 to 7 heavily overlapping fragments; correct for chains | Replace (section 6.3) |
| R-goodness, hydrogen caps, fragment charges | Present as readable rules | Use as specification |
| Viewer | Java3D and Swing | Replace |

**The Java code stays in the repository permanently.** The 2009 paper [3] refers to it, so it is part of the published record. It is never removed, moved or rewritten, even when the Rust version covers the same ground. Its known errors are documented here rather than fixed there. The README will say which version is historical and which is current.

## 3. Approaches considered

### Overall

| Approach | Trade-off | Decision |
|---|---|---|
| Port the Java line by line | Familiar structure, but carries over a slow integral design and known errors | Rejected |
| Rust application around an existing engine | Fastest route to a product, but not the engine the author wants to build | Rejected |
| New Rust engine, then MTA and the application on top | Most work; full control of integrals, gradients and data | **Chosen by the author** |

### Learned fragmenter

| Approach | Trade-off | Decision |
|---|---|---|
| Fine-tune MoLFormer alone to mark cuts | Quick, but it reads SMILES and so has no 3D geometry, and defaults to 202 tokens | Rejected |
| Hybrid scorer: rules propose, a model ranks, a search selects | More parts, but every candidate is valid and MoLFormer's value can be measured | **Chosen by the author** |
| Generative model trained by reward | Most novel, most expensive to train | Possible follow-up using the same data |

### Two-electron integrals (my call)

| Method | Role |
|---|---|
| Head-Gordon-Pople / Obara-Saika recurrences | Main production path for s, p and d shells, with generated kernels |
| Rys quadrature | High angular momentum (f, g), where its small memory use helps |
| McMurchie-Davidson | Plain, slow, independent version used only in tests |
| Density-fitted Coulomb (RI-J) | Optional approximation, off by default, always reported in the output |

## 4. Shape of the system

Five projects, built in order. Each is useful alone and gets its own implementation plan.

| # | Project | Depends on | Usable result |
|---|---|---|---|
| 1 | Quantum engine | none | Command-line and Python HF/DFT energies and gradients |
| 2 | Optimizer | 1 | Optimized geometries |
| 3 | MTA | 1, 2 | Large-molecule energies, gradients, optimization |
| 4 | Desktop application | 1 to 3 | The IDE |
| 5 | Learned fragmenter | 3 | A trained scorer and a fair comparison |

Pilot data for project 5 can be generated as soon as project 3 works, before project 4 is finished.

### Code layout (my call)

A Cargo workspace in `rust/` at the repository root, beside the Java tree:

| Crate | Responsibility | Depends on |
|---|---|---|
| `meta-mol` | Atoms, geometry, bonds, rings, units, file formats | none |
| `meta-basis` | Basis sets, shells, Cartesian and spherical functions | `meta-mol` |
| `meta-ints` | One- and two-electron integrals and derivatives, screening | `meta-basis` |
| `meta-scf` | HF and Kohn-Sham SCF, grids, functionals, gradients | `meta-ints` |
| `meta-opt` | Geometry optimizer | `meta-mol` |
| `meta-mta` | Fragmenters, sign expansion, caps, assembly | `meta-mol` |
| `meta-jobs` | Job scheduling, progress events, run records | `meta-mol` |
| `meta-py` | Python package `metastudio` | all of the above |
| `meta-cli` | Command-line program | all of the above |
| `meta-app` | Desktop application | all of the above |

Two interfaces, defined in `meta-mol`, hold this together:

```rust
/// Anything that gives an energy and gradient for a geometry.
trait EnergyModel {
    fn evaluate(&self, molecule: &Molecule, need: Need) -> Result<Evaluation, Error>;
}

/// Anything that divides a molecule into overlapping fragments.
trait Fragmenter {
    fn fragment(&self, molecule: &Molecule, limits: &Limits) -> Result<FragmentSet, Error>;
}
```

- The engine is an `EnergyModel`. MTA is also an `EnergyModel` that wraps another one. The optimizer therefore works on both without knowing which it has.
- Manual, rule-based and learned fragmentation are all `Fragmenter`s.
- Internal units are bohr and hartree. File and user-interface units are ångström. Conversion happens only when reading and writing.

## 5. Project 1: quantum engine

### 5.1 Scope

| Area | First version |
|---|---|
| Methods | RHF, UHF, RKS, UKS |
| Functionals | SVWN5, PBE, B3LYP, PBE0. B3LYP is offered with both VWN5 and VWN-RPA correlation, named separately |
| Derivatives | Analytic gradients for all of the above |
| Basis sets | STO-3G, 3-21G, 6-31G and 6-311G families with polarization and diffuse functions, cc-pVDZ, cc-pVTZ, def2-SVP, def2-TZVP |
| Shells | Energies to g, gradients for basis functions to f |
| Elements | H to Kr without effective core potentials |
| Properties | Dipole, Mulliken charges, orbitals, density and electrostatic potential on a grid |

**Both Cartesian and spherical d functions are required.** The basis-function counts in the MTA papers match Cartesian d functions, for example 1185 for taxol in 6-31G(d,p) and 565 for α-tocopherol in 6-31G(d).

After the first version, in this order **(my call)**: D3(BJ) dispersion, since plain B3LYP lacks it and it matters for large molecules; MP2 energy, which the Java code has and the papers tested; then Hessians (section 6.7).

### 5.2 Two-electron integrals

This is a firm requirement from the author: no function-by-function evaluation.

- Work on whole shell quartets, with precomputed shell-pair data and negligible primitive pairs dropped.
- Generate the recurrence kernels at build time for each angular momentum class. Do not hand-write them.
- Group quartets of the same class so SIMD evaluates several at once. Support AVX2 and NEON, with a portable fallback, chosen at run time.
- Evaluate the Boys function from a table with a short series, and an asymptotic form at large arguments.
- Screen with Schwarz bounds combined with the density. Build Coulomb and exchange with separate thresholds.
- Use incremental Fock builds, with a full rebuild at intervals to stop error building up.
- Spread quartet batches over threads by work stealing. Each thread owns its Fock buffer.
- Contract derivative integrals with the density as they are formed. Never store them.

### 5.3 SCF

- Starting guess: superposition of atomic densities. MTA can supply a better one.
- Convergence: bounded DIIS (8 vectors), with damping or level shifting when it stalls.
- Orthogonalization drops near-dependent combinations. Diffuse basis sets need this.
- Defaults: energy change below 1e-8 hartree and largest orbital-gradient element below 1e-6.
- **A calculation that does not converge returns an error, never an energy.**

### 5.4 DFT grid

- Atom-centred Lebedev grids with a radial quadrature and smooth partitioning.
- Default (75,302) with pruning. Fine setting (99,590).
- Gradients include grid-weight derivatives, so they agree with finite differences of the energy.
- Functionals are written by hand and checked point by point against libxc values.

### 5.5 Dependencies (my call)

- `faer` for dense linear algebra. It is pure Rust, so installation on Windows stays simple.
- `rayon` for threads.
- Integrals, SCF, grids and functionals are our own code. No external integral library is linked.
- Basis-set data comes from the Basis Set Exchange, replacing the rounded XML tables in the Java tree.

### 5.6 Acceptance

| Check | Requirement |
|---|---|
| Integrals | Agree with the McMurchie-Davidson version to 1e-12 for every shell class |
| HF energies | Within 1e-7 hartree of PySCF for about 30 small molecules |
| DFT energies | Within 1e-6 hartree of PySCF using identical grids |
| Gradients | Within 1e-6 hartree/bohr of finite differences, including open-shell and d-function cases |
| Invariance | Energy unchanged by moving the molecule; for DFT rotation, within grid error |
| Speed | α-tocopherol HF/6-31G(d) within 3 times PySCF's time on the same machine and thread count |

The speed target is a gate, not a hope: project 3 does not start until it is met or the author accepts a different figure. Within 2 times is the goal.

PySCF is used only to make reference files, which are stored as data. It is not needed to build or test the project.

## 6. Project 3: MTA

The method follows Ganesh et al. [1], with Hessians from Rahalkar et al. [2].

### 6.1 Units and valid cuts (my call)

The molecule is first grouped into units that are never split:

- each heavy atom with its hydrogens;
- atoms joined by a double, triple or aromatic bond;
- an oxygen or sulfur with only one neighbour, with that neighbour, as in carboxylate, nitro and sulfone groups;
- rings of up to 8 atoms, with fused rings kept together.

A fragment is a set of units. Any overlap of fragments is then also a set of units, so every cut, including those in overlap fragments, is at a single bond outside small rings. Large rings such as cyclodextrin can still be cut.

If one unit exceeds the size limit, as in a large fused sheet, the program stops and says so. An explicit option allows such cuts.

### 6.2 Rule-based fragmentation

Inputs: geometry, requested R-goodness, and maximum fragment size in atoms.

1. Walk the bonded skeleton. Centre a sphere of the requested radius on every other heavy atom. Each sphere's atoms, completed to whole units, form an initial fragment.
2. Compute R-goodness for every atom. Add a sphere centred on any atom below the request.
3. Merge the pair of fragments with the greatest overlap, breaking ties by distance, while the result stays within the size limit. Repeat until no merge fits.
4. Remove fragments contained in others.
5. Recheck R-goodness. If the request cannot be met within the size limit, return an error naming the atoms responsible.

Steps 1 and 3 come from the flow chart in [1]. Steps 2, 4 and 5 make it complete and deterministic, because [1] refers to earlier articles for the details. We may therefore not reproduce the published fragments exactly.

**R-goodness.** For an atom in a fragment, the distance to the nearest atom not in that fragment. For an atom, the best value over all fragments. For the scheme, the smallest value over all atoms. Following the Java code, it is also reported without pendant atoms, meaning atoms with exactly one bond.

Typical values: 3 to 4 Å for millihartree accuracy, and 5 to 6 Å for compact structures such as an α-helix [1].

### 6.3 Fragment signs

The total energy is a signed sum over fragments and their overlaps [1, eq. 4]:

E = Σ E(fᵢ) − Σ E(fᵢ∩fⱼ) + … + (−1)^(k−1) Σ E(fᵢ∩fⱼ∩…∩f_k)

Listing every combination is what the Java code attempts, and it is error-prone and exponential. Instead, build the sum one fragment at a time from a map of atom set to integer coefficient:

```
for each fragment F:
    new = copy of terms
    new[F] += 1
    for each (S, c) in terms:
        if S ∩ F is not empty: new[S ∩ F] -= c
    terms = new without zero coefficients
```

This gives the same result. In a scratch test it matched brute force on 1,500 random sets, and a 400-fragment chain gave 799 terms in 0.04 s.

**Checked on every run:** each atom, each bond, and each atom pair that shares a fragment must have a net count of exactly 1. If not, the run stops.

### 6.4 Hydrogen caps

- Each cut bond from kept atom *a* to removed atom *b* gets a hydrogen on the line from *a* to *b*, at the sum of the covalent radii of *a* and hydrogen. This is the Java rule and agrees with [1].
- Reject a fragment, including an overlap fragment, if two caps are too close together. "Too close" means under 1.2 Å **(my call)**. The fragmenter adds the unit that joins them. If the clash is in an overlap fragment, it adds that unit to every main fragment that forms the overlap, then rebuilds the signs. If this exceeds the size limit, the candidate is rejected.

### 6.5 Gradient

The published gradient sums fragment gradients over real atoms and treats cap contributions as cancelling [1]. That is not exactly the derivative of the MTA energy, and the mismatch can slow an optimizer near a minimum.

**Default (my call):** pass each cap's gradient *g* back to the atoms that define its position. With *u* the unit vector from *a* to *b*, *r* their distance and *d* the cap distance:

- on *b*: (d/r) (g − (g·u) u)
- on *a*: g − (contribution on *b*)

This was checked against finite differences in a scratch test. The published form remains available as an option for comparison.

### 6.6 Charged systems

- Fragment charge is the sum of formal charges of its atoms, assigned once on the whole molecule. The Java valence-counting rule is not used.
- When two charged groups never share a fragment, add the pair correction E(ij) − E(i) − E(j) [1, eq. 7] to energy and gradient. In [1] this cut the error for a zwitterion from 16.6 to 2.4 kcal/mol.
- Caps keep fragments closed-shell. For open-shell molecules, the user names the atoms carrying the unpaired electrons, and the first version requires them to lie in one unit.

### 6.7 Hessians and frequencies

Last milestone of this project. The Hessian uses the same signed sum [1, eq. 6; 2, eq. 3]. Fragment Hessians come from finite differences of analytic gradients, which is how [2] describes the DFT case.

### 6.8 Running fragments

- Largest jobs first. Each worker takes the next job when it finishes, as in the lazy scheduling of [1].
- Many small fragments run side by side; a few large ones each use several threads.
- Identical fragments are computed once. Each fragment's density is kept as the starting guess for the next geometry.
- A failed fragment is retried once with safer SCF settings. If it still fails, the whole MTA evaluation fails and names the fragment.
- First version: one machine. Jobs and results are plain serializable data, so remote workers can follow without changing the method.

### 6.9 Run records

Every run stores the geometry, fragments, signs, R-goodness, method, energies, gradients, times, machine and program version. This serves restarts, the job viewer and project 5. Records stay on the user's machine.

### 6.10 Acceptance

No data survives from the original work, so **every experiment is run fresh**. The published numbers are a guide to the overall trend, not values to match. The measure is the **error of MTA against our own full calculation** at the same geometry and method.

Starting coordinates come from public datasets, with sources recorded in `benchmarks/molecules/README.md`. Seven structures are in place: α-tocopherol, taxol, α-cyclodextrin, folic acid, cholesterol, β-carotene and the 1PRB protein. Polyglycine will be generated as Ac-(Gly)20-NHMe, whose formula matches the paper. γ-Cyclodextrin will be extracted from a PDB entry. Each structure is optimized with a stated method, and that geometry is then fixed for all comparisons.

For orientation only, errors calculated from Table II of [1], in millihartree:

| Molecule | Level | R-goodness 4–5 Å | R-goodness 2–3.5 Å |
|---|---|---|---|
| α-tocopherol | B3LYP/6-31++G(d,p) | 0.03 | 0.06 |
| Taxol | B3LYP/6-31G(d,p) | 0.08 | −0.79 |
| γ-cyclodextrin | B3LYP, see note below | 0.42 | 10.64 |
| Extended polyglycine | B3LYP/6-31G(d,p) | 0.43 | 2.45 |
| α-helix polyglycine | B3LYP/6-31G(d,p) | 12.10 | 55.26 |

Requirements, which test our own consistency and the published trend:

1. If one fragment holds the whole molecule, MTA equals the full calculation to SCF accuracy.
2. The MTA gradient matches finite differences of the MTA energy to 1e-6 hartree/bohr.
3. Trends agree with [1]: error generally falls as R-goodness rises, extended molecules reach roughly millihartree accuracy at 4–5 Å, and compact ones such as the α-helix need more. A clear departure is investigated and explained, not tuned away.
4. MTA and full optimizations of α-tocopherol from the same start reach the same minimum, with bond lengths within 0.001 Å.
5. MTA is faster than our full calculation at 1,000 or more basis functions with a comparable setup.

**Oddities in the printed numbers.** These no longer affect the work, but matter if the tables are quoted.

- [1] Table II gives 1480 functions for γ-cyclodextrin in 6-31G(d,p). By our count that is 6-31G(d); 6-31G(d,p) would be 1720.
- [1] Table III gives initial polyglycine energies near −4606 hartree and final ones near −4406. The first looks like a misprint.
- [1] states a 3.7 millihartree MP2 difference for taxol. The printed energies differ by 2.7.
- [2] gives both 3670 and 3760 functions for (H3BO3)40. Our count is 3760.
- [1] gives the α-tocopherol R-goodness as 4.8 a.u., while the tables use Å.

## 7. Project 2: optimizer

Built before MTA, but described here because part of it concerns fragments.

- Quasi-Newton steps with a trust radius in redundant internal coordinates. Separate molecules, such as water clusters, also get translation and rotation coordinates. If the coordinates break down, rebuild them, then fall back to Cartesian.
- BFGS updates from a simple model Hessian. An MTA Hessian can be supplied later.
- Default convergence: largest gradient component 4.5e-4 and RMS 3e-4 hartree/bohr, with matching step limits. This is slightly tighter than the 5e-4 mostly used in [1].
- With MTA, the fragments stay fixed while R-goodness holds. If it drops below the request, refragment, keep the Hessian, and restart the energy comparison, because the energy scale has shifted slightly.
- Every step is saved, so a stopped run can resume.

Acceptance: reaches the same minima as an established optimizer on about 20 small molecules, in no more than 1.5 times the steps.

## 8. Project 4: desktop application

The 2009 paper [3] sets the character: everything is programmable, common tasks are visible, and large molecules are practical to navigate.

The details are in the [design of the desktop application](2027-01-01-desktop-application-design.md), which decides where the two differ.

### Kept from the original

- Workspaces that group molecules, fragment schemes, properties, scripts and results.
- The one-line Find language, for example `c, showonly` and `1, 2, dist`.
- Several synchronized camera views of one scene.
- Manual fragmentation with selection tools, live R-goodness, and a list of the weakest atoms.
- Job tracking with energy, gradient and current geometry.
- File formats: XYZ, PDB, MOL, SDF, MOL2, cube, and GAMESS and Gaussian input and output.

### New

- Fragment schemes compared side by side by R-goodness, size, estimated time and, once known, error.
- Orbitals, density and electrostatic potential computed directly by the engine.
- Python scripts instead of BeanShell, using the same package as the command line. Old scripts are not converted.

```
+--------------------------------------------------------------+
| Find: [ c, showonly          ]          Molecule: taxol   v  |
+------------+--------------------------------+----------------+
| Workspace  |                                | Fragments      |
|  taxol     |                                |  f1  48 atoms  |
|   scheme A |         3D view                |  f2  51 atoms  |
|   scheme B |                                | R-goodness 4.1 |
|   results  |                                | Weakest: C24   |
|  scripts   |                                | [Run energy]   |
+------------+--------------------------------+----------------+
| Jobs: taxol opt  step 12  E -2927.8961  Gmax 0.0031  [stop]  |
+--------------------------------------------------------------+
```

### Technology (my call)

`wgpu` for 3D and `egui` for the interface, on Windows, macOS and Linux. The engine runs in a separate process, so a failed calculation cannot take down the window. This choice gets a short trial at the start of project 4, and the detailed screens get their own design with mock-ups.

**Trial, 1 January 2027: the choice stands.** A throwaway window with `eframe` 0.38.1 and the `wgpu` 30.0.2 it uses, release build, on Windows 11 with the built-in Intel Iris Xe graphics. Copies of taxol, drawn without waiting for the screen, at 1400 × 860:

| Atoms | One view, frames/s | Four views, frames/s | Four views, smoothed edges, frames/s |
|---|---|---|---|
| 113 | 948 | 805 | 805 |
| 10,057 | 842 | 757 | 720 |
| 50,059 | 908 | 528 | 327 |
| 200,010 | 456 | 184 | 129 |

- Atoms and bonds are flat rectangles that the graphics card shades as exact spheres and cylinders, so they stay round at any size.
- Finding the atom under the pointer among 200,010 took 1.7 ms. A window at rest draws nothing.
- `1, 2, dist`, entered as keyboard events, measured the distance in the 3D view.
- The engine ran as a separate process on all threads and sent each optimization step. The slowest frame meanwhile took 17 ms. Killing the engine left the window working.
- The program is 14 MB and showed its second frame after about 0.3 s, 0.8 s at the first start.
- `egui` renames parts of its interface often, so its version stays fixed and is raised on purpose. `wgpu` has to be the version that `egui` uses, not the newest.
- **Not tried:** macOS and Linux, which the automatic checks will build from the first pull request on; see-through surfaces; file dialogs; screen readers.

## 9. Project 5: learned fragmenter

### 9.1 How it works

1. **Propose.** The rule-based fragmenter runs with varied radii, sizes, starting points and merge orders. Every candidate passes the checks in section 6.
2. **Predict.** A model estimates energy error and gradient error. Time comes from a formula fitted to measured run times, not a neural network.
3. **Select.** Choose the fastest candidate within an error limit, or the most accurate within a time limit. A local search then improves the best few.

The model only ranks candidates that are already valid. A poor prediction can cost accuracy or time but cannot produce an invalid energy expression. Its error estimate is shown as an estimate, never as a bound.

### 9.2 Model

- MTA error comes from interactions between atoms that never share a fragment. The model therefore predicts contributions from those missing pairs, using element, bonding and 3D surroundings, and sums them.
- A 3D graph network supplies the atom descriptions.
- MoLFormer atom features are an optional extra input, always tested with and without. Features come from the heavy atoms in the SMILES, and hydrogens take those of their parent atom. Molecules beyond the 202-token default run without them.
- Several models are trained together, and their disagreement signals low confidence. When confidence is low, use the rule-based fragmenter.

### 9.3 Data

- **Pilot:** about 100 molecules of 40 to 80 atoms, about 20 schemes each, at HF/6-31G(d). A subset is repeated at B3LYP and with a larger basis.
- **Full set, only if the pilot passes:** about 2,000 molecules, including folded, hydrogen-bonded, charged and conjugated cases, and geometries away from minima.
- Labels are signed energy error, gradient error and time.
- Test molecules are separated by chemical scaffold. A second test set holds larger molecules than any used in training.

### 9.4 Baselines and stopping points

Baselines: rule-based defaults; best R-goodness for the same predicted cost; a plain search using a simple distance-based error formula; and a random valid candidate. QFRAGS [4] is related work, but it targets many-body expansions, so its published errors are not directly comparable.

| Gate | Continue only if |
|---|---|
| A. Is there anything to learn? | Schemes of similar cost and R-goodness differ in error by at least 2 times in the pilot |
| B. Does it transfer? | Scheme rankings at HF/6-31G(d) correlate with B3LYP rankings (Spearman 0.7 or higher) |
| C. Does learning help? | The model beats every baseline on held-out molecules |

**Success:** at equal cost, median error at least 30% below the best baseline on the larger, unseen molecules, with no worse 95th-percentile error. Whatever the outcome, report it with the MoLFormer comparison.

### 9.5 Tools (my call)

Training in Python with PyTorch, kept in `ml/`. The finished model is exported to ONNX and run from Rust, so users need no Python for it. Model weights are published separately from the source.

## 10. Rules for all projects

- **Errors are explicit.** Unconverged, invalid or unsupported calculations return an error that says what to change.
- **Tests come first.** Physics is checked against finite differences, invariance, independent implementations and stored references.
- **Test time.** The everyday suite finishes in about a minute. Long molecules run in a separate suite.
- **Speed is measured.** Benchmarks run on fixed molecules and thread counts, and regressions are reported.
- **Every result records** method, basis, functional variant, grid, thresholds, program version and approximations.
- **Licence:** MIT, as now. New dependencies must be compatible.
- **Papers:** cited only. Published PDFs are never added to the repository.

## 11. Main risks

| Risk | Response |
|---|---|
| Integrals are correct but slow | Speed gate before MTA; generated kernels; benchmarks from the first shell class |
| Fragmentation details differ from the original | Compare error trends, not fragments; adopt details if the earlier article [5] becomes available |
| MTA error is larger for compact molecules | Report R-goodness and warn; include helices in tests and training |
| Little left to learn beyond R-goodness | Gate A, tested on a small pilot |
| Scope is large for a small team | Projects ship separately; each has a usable result |

## 12. Input that would help

This does not block project 1.

- The article with the fragmentation details [5].

## References

1. V. Ganesh, R. K. Dongare, P. Balanarayan, S. R. Gadre, *J. Chem. Phys.* **125**, 104109 (2006). https://doi.org/10.1063/1.2339019
2. A. P. Rahalkar, V. Ganesh, S. R. Gadre, *J. Chem. Phys.* **129**, 234101 (2008). https://doi.org/10.1063/1.2978387
3. V. Ganesh, *J. Comput. Chem.* **30**, 661 (2009). https://doi.org/10.1002/jcc.21088
4. F. Yu et al., "Automatic molecular fragmentation by evolutionary optimisation", *J. Cheminformatics* (2024).
5. S. R. Gadre, V. Ganesh, *J. Theor. Comput. Chem.* **5**, 835 (2006).
6. MoLFormer-XL model files. https://huggingface.co/ibm/MoLFormer-XL-both-10pct
