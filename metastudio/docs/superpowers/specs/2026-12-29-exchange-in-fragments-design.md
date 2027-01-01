# Molecular Tailoring Inside the Integrals: Design

A second MTA flow, beside the capped one of [the main design](2026-12-25-metastudio-rust-design.md), section 6, and its [plan](../plans/2026-12-28-molecular-tailoring.md). It replaces nothing there.

> **Status, 1 January 2027: not to be built as designed.** With basis sets larger than STO-3G the SCF
> of section 5 can collapse or fail to converge. A stable form was found, but its errors are 14 to
> 1,800 times those of the capped flow with the same fragments. Section 9 has the figures. Sections
> 1 to 8 are the design as it was before, with corrections marked.

Items marked **(my call)** are Claude's choices. Energies are in millihartree (mEh) unless stated.

## 1. Intent

The published MTA computes each fragment as a molecule of its own, with hydrogen caps, and adds up the energies. The author wants to explore, in addition, an MTA that works **inside the computation of the integrals**: one SCF for the whole molecule, in which the fragments decide what is computed.

**Goals**

- An SCF energy and gradient of the whole molecule in which exchange is limited to fragments, from the same automatic fragmentation as the capped flow.
- A fair comparison of both flows: same molecules, same fragments, error against our own full calculation.
- Then exchange fitted fragment by fragment, if that proves faster in our engine.

**Not goals**

- Replacing the capped flow. The whole-molecule matrices and their diagonalization remain here, so the capped flow is still the one for very large molecules.
- Hessians, MP2, or several machines.
- Fragment-limited Coulomb integrals (section 3 shows why).

**It would be a failure if** the new flow were presented as faster on the strength of integrals that ordinary screening would have left out anyway.

## 2. The idea

With the density matrix D of the whole molecule, exchange is

    K_μν = Σ_λσ D_λσ (μλ|νσ)

A shell quartet has functions on up to four atoms. **It contributes to exchange only if one main fragment contains all four atoms.** Everything else is as in the full calculation: overlap, kinetic energy, attraction by all nuclei, Coulomb repulsion, DFT integration, diagonalization.

What follows from this:

- **No caps.** No bond is cut, so caps, clashes between them and their share of the gradient do not arise.
- **No signs with exact integrals.** Adding fragments and subtracting overlaps counts each quartet inside any fragment exactly once, and every other one not at all. So the MTA sum equals a yes-or-no question for each quartet. This held for 280,000 random sets of four atoms in the prototype's 14 fragmentations. The prototype used the signed sum; the engine can ask the question.
- **Charged groups need no correction,** because all Coulomb terms are complete.
- **It is a proper SCF (corrected: only formally; it is not stable, see section 9).** The rule depends on atoms only and has the symmetry of the integrals. So the Fock matrix is the derivative of the energy, and the usual gradient formula holds with the same rule applied to its exchange part.
- **One fragment that holds the whole molecule gives the full calculation.**

The error is the exchange between places that never share a fragment. It has no guaranteed sign or bound.

## 3. What was tried first

A throwaway script around PySCF 2.15.1, with fragments from the Python prototype of the capped flow. HF/STO-3G unless noted. Errors against the full calculation; both flows used the same main fragments.

| Molecule | R-goodness, Å | Capped MTA | Exchange in fragments, SCF | All integrals in fragments, estimate |
|---|---|---|---|---|
| α-Tocopherol, 81 atoms | 3.58 | −0.041 | 0.0009 | −12.0 |
| | 4.05 | −0.002 | 0.0001 | −7.8 |
| the same, 6-31G(d) | 3.58 | −0.027 | 0.0066 (estimate) | not run |
| | 4.05 | −0.004 | −0.0010 (estimate) | not run |
| Ac-(Gly)10-NHMe extended, 82 atoms | 3.73 | 0.779 | 0.0034 | −3.9 |
| Ac-(Gly)10-NHMe α-helix, 82 atoms | 3.42 | 12.57 | 0.0009 | −135.5 |
| | 4.28 | 2.71 | below 0.0001 | −3.2 |
| Zwitterionic (Gly)8, 59 atoms | 3.63 | 21.86, or 2.57 with the pair correction | 0.0054 | 12.8 |
| β-Carotene, 96 atoms | 3.53 | not run | 0.207 | −33.0 |
| | 4.01 | not run | 0.038 | −13.3 |

"Estimate" is the change of the energy at the density of the full calculation, without a new SCF. The two 6-31G(d) estimates used a density from a loosely converged fitted SCF.

**What it settled**

- **Exchange is local enough, Coulomb terms are not.** Limiting everything leaves out large attractions and repulsions that do not cancel.
- **Conjugated molecules are the hard case,** as expected from their delocalized electrons.
- **Leaving out integrals is not by itself a gain.** Ordinary screening drops mostly the same ones. The table gives the estimated work, relative to screening at 1e-10, against the error in the energy; the two methods estimate work and error with slightly different screening rules.

| | Screening at 1e-7: work, error | Fragments, with screening at 1e-10: work, error |
|---|---|---|
| Glycine, extended, 3.73 Å | 0.45, 0.003 | 0.60, 0.004 |
| Zwitterion, 3.63 Å | 0.47, 0.002 | 0.73, 0.006 |
| β-Carotene, 3.53 Å | 0.45, 0.005 | 0.44, 0.230 |

- **Fitting inside fragments may be a gain.** One exchange build for α-tocopherol/6-31G(d), 534 functions, 16 threads, one run each, partly on battery power, so only a hint:

| Exchange | Time | Error of the fragments alone |
|---|---|---|
| Whole molecule, exact | 43.9 s | |
| Whole molecule, fitted | 24.8 s | |
| Fragments at 3.58 Å, exact | 26.3 s | 0.007 |
| Fragments at 3.58 Å, fitted | 13.6 s | 0.008 |
| Fragments at 4.05 Å, fitted | 20.7 s | −0.001 |

  Fitting itself was off by 1.2, with or without fragments. For the helix at 4.28 Å fitting in fragments saved almost nothing: 31.4 s against 34.3 s, on a machine shared with other runs.

**Not tried:** a full SCF with a basis set larger than STO-3G, which section 9 adds; gradients, density functionals, optimization, anything above 96 atoms, and α-cyclodextrin, whose run was stopped by its time limit.

## 4. Approaches

| | What it does | For | Against |
|---|---|---|---|
| A. Exact exchange in fragments | Skips quartets outside all fragments | Small change; gradient included; error is that of the fragments alone | Little or no time saved over screening |
| B. Fitted exchange in fragments | Dense three-index matrices for each fragment | Likely the fast one, more so with larger basis sets | New fitting set, exchange and gradient code; two errors at once |
| C. All integrals in fragments | Limits Coulomb terms too | Closest to a sum over fragments | Errors of 3 to 135 mEh. Ruled out |

**Chosen by the author:** A first, then B. A is the reference that B is checked against. B is built only if it passes the test in section 6.

## 5. Stage 1: exact exchange in fragments

### Where it goes

| Part | Change |
|---|---|
| `meta-scf`, new `ExchangeFragments` | Made from lists of atoms. Answers whether four atoms share a fragment |
| `ScfOptions` | An optional `ExchangeFragments`; without one nothing changes |
| `JkBuilder` | Asks for exchange from a quartet only if it is allowed. Coulomb is untouched |
| Gradient | The exchange part of the weights is zero for quartets that are not allowed, also in the bound used for screening |
| `meta-mta` | Chooses and keeps the fragments, as for the capped flow |
| Command line and Python | Join the two |

- **Fast test (my call):** for every pair of atoms, one bit per main fragment that contains both. Four atoms share a fragment exactly if the bits of the first pair and the second pair have one in common.
- **No dependency between the crates (my call).** `meta-scf` takes plain lists of atoms and `meta-mta` stays free of the engine, as the plan requires.
- **Same fragments as the capped flow (my call),** including atoms added there to mend clashes of caps. This flow does not need those, but equal fragments make the comparison fair.
- **It needs only PR 1 of the MTA plan** (automatic fragmentation). It can come before or after the capped energies.

### What the user sees

```
metastudio energy|gradient|optimize FILE --method M --basis B --fragment-exchange [Å, default 4]
    [--max-atoms N] [--fragments FILE]
```

In Python, `ms.QM("hf", "6-31g*", fragment_exchange=4.0)`. The names are **my call**.

- The result says that exchange is limited to fragments, with their number and R-goodness. So do the JSON record, under its approximations, and the label in an optimization's history file, so that a run cannot be resumed with other settings.
- With `--mta` as well: an error, since these are two different methods.
- With a functional without exact exchange, such as PBE: an error that says there is nothing to limit.
- With `--density-fitting`: allowed for energies, as today. There, exact integrals serve exchange only, so quartets left out save time. Without it most of them are still needed for Coulomb.
- Dipoles, charges and orbitals are available, because there is one density for the whole molecule.
- Open-shell molecules need no list of radical atoms.

### Optimization

Fragments stay while R-goodness meets the request; clashes of caps are ignored. When they change, the energy shifts slightly, and the evaluation's `surface` changes, which the optimizer already handles.

### Risks

| Risk | Response |
|---|---|
| The limited exchange matrix loses a property that keeps SCF stable, so it converges badly with small fragments | Record iterations at 2, 3 and 4 Å beside the full SCF; if it fails, the usual error, with advice to raise R-goodness |
| Diffuse functions reach beyond the fragments | Test 6-31++G(d,p) before recommending a default for such basis sets |
| Delocalized electrons | β-Carotene is in the comparison; the documentation says so |

### Acceptance

1. One fragment with the whole molecule gives the full energy to 1e-9 hartree and the full gradient to 1e-8 hartree/bohr.
2. The exchange matrix equals the signed sum over fragments and overlaps, each computed with its own functions only, to 1e-9.
3. The gradient matches finite differences of the energy to 1e-6 hartree/bohr, for HF, B3LYP and an open shell.
4. For α-tocopherol, both polyglycines, a zwitterion, β-carotene and α-cyclodextrin, at 3, 4 and 5 Å: a table of energy and gradient error for this flow and the capped one. Errors are expected to fall with R-goodness. A departure is explained, not tuned away.
5. α-Tocopherol optimized with fragments and in full reaches the same minimum, with bond lengths within 0.001 Å.
6. Time and number of quartets are reported against the full calculation **at equal error**, with screening loosened to match. No speed is required of this stage.

## 6. Stage 2: exchange fitted in fragments

For each main fragment and each overlap, with its sign, exchange is computed from the block of D that belongs to it, by fitting products of its functions with fitting functions on its own atoms. Here the signs are needed, because each term has its own fit.

- **Fitting set (my call):** def2-universal-jkfit, from the same source as the present basis sets. The present def2-universal-jfit is for Coulomb only.
- **Coulomb** is fitted for the whole molecule by the existing code.
- **Gradients** are part of this stage. There are none yet with any fitting, so this also brings them to fitted Coulomb.
- **Memory** is the limit: the three-index integrals of the 58-atom fragment of α-tocopherol take 1.6 GB in 6-31G(d). They are kept if they fit, otherwise computed again.

**The test before building it.** A trial in our engine, for energies only: α-tocopherol, the extended polyglycine and α-cyclodextrin in 6-31G(d), at 4 Å, on mains power, each run at least twice in alternating order. It is compared with

- fitted Coulomb and exact exchange with ordinary screening, the fastest we have now;
- exchange fitted for the whole molecule, to see whether the fragments help or only the fitting.

Go on if a whole SCF is **at least 1.5 times as fast as both (my call)** for at least two of the three, and fragments add less than 0.1 mEh to the error of fitting. Otherwise report the figures and stop, with stage 1 kept. The author decides either way. This stage gets its own plan.

## 7. Related work

From a brief search, so not a claim that nothing closer exists. No paper with this exact scheme turned up.

- The first MTA put together a density matrix from those of fragments: S. R. Gadre, R. N. Shirsat, A. C. Limaye, *J. Phys. Chem.* **98**, 9165 (1994). Citation and content from a secondary source; the article was not read.
- A. P. Rahalkar et al., "Tailoring approach for obtaining molecular orbitals of large systems", *J. Chem. Sci.* (2012): molecular orbitals of the whole molecule from MTA.
- X. He et al., "Divide and Conquer Hartree−Fock Calculations on Proteins", *J. Chem. Theory Comput.* (2010): subsystems for the diagonalization instead. Densities of fragments as a starting guess saved SCF iterations.
- F. Ballesteros et al., *J. Chem. Phys.* (2023): density matrix from overlapping fragments, then one Fock build.

A starting guess from fragments would suit this flow too. It is left for later.

## 8. Order of work

**Corrected:** step 1 is done. Steps 2 and 3 are not started, because of section 9.

1. PR 1 of the MTA plan: automatic fragmentation. Both flows need it.
2. Stage 1 as one pull request, with its comparison. The capped column of the table needs PR 2 of the MTA plan, and is added when that exists.
3. The test of section 6, then the author's decision.

The other pull requests of the MTA plan do not depend on this and keep their order.

## 9. What was found afterwards

Throwaway scripts around PySCF 2.15.1, for Hartree-Fock on two straight alkanes and an all-trans polyene, C10H12. Geometries are idealized, not optimized. Fragments are those of `metastudio fragment`. d functions are Cartesian.

### The design is not stable

Error against the full calculation. The full SCF took 7 to 9 iterations.

| Molecule, basis set | R-goodness, Å | At the full density | After SCF | Iterations |
|---|---|---|---|---|
| Hexane, STO-3G | 2.54 | 6.01 | 5.83 | 7 |
| Hexane, 6-31G(d) | 2.54 | 31.3 | **about −278,000** | not converged in 50 |
| Hexane, 6-31G(d) | 3.90 | 0.005 | 0.229 | 18 |
| Decane, STO-3G | 3.90 | 0.0003 | −0.0011 | 7 |
| Decane, 6-31G | 3.90 | 0.188 | 1.49 | **not converged in 50** |
| Decane, 6-31G(d) | 5.07 | −0.002 | −0.088 | **not converged in 50** |

**Likely cause:** the matrix of all exact integrals has no negative eigenvalues, and with quartets left out it has. The SCF can then lower the energy by moving electrons into the missing part. Larger basis sets make that easier. The runs of section 3 were in STO-3G, or without a new SCF, so they did not show it.

### Three other forms

1. **One fragment for each localized orbital,** cut off at the edge of the fragment: no signs, but worse. None of six cases converged. Basis functions overlap, so an orbital that is cut off can become larger than the whole one.
2. **The same with Boys orbitals, projected onto the fragment** by least squares instead of cut off: no collapse, but three of six cases did not converge in 30 iterations. Errors were 0.3 to 22.
3. **The signed sum, projected:** for each fragment and overlap, the density and the exchange matrix are projected onto its functions. **This was stable in every case,** with as many iterations as the full SCF.

The third form, beside the capped flow with the same fragments:

| Molecule, basis set | R-goodness, Å | Projected exchange | The same, with exact exchange once at the end | Capped MTA |
|---|---|---|---|---|
| Hexane, 6-31G(d) | 2.54 | −95.4 | 9.08 | −1.18 |
| Hexane, 6-31G(d) | 3.90 | −2.51 | 0.255 | 0.010 |
| Hexane, 6-31+G(d) | 3.90 | −15.6 | 1.52 | 0.009 |
| Decane, 6-31G | 3.90 | −14.3 | 1.43 | 0.022 |
| Decane, 6-31G(d) | 3.90 | −12.1 | 1.18 | 0.024 |
| Decane, 6-31G(d) | 5.07 | −0.83 | not run | −0.005 |
| C10H12, 6-31G(d) | 3.75 | −7.42 | 0.856 | 0.542 |
| C10H12, 6-31G(d) | 4.83 | −1.10 | 0.087 | 0.066 |

- The error falls with R-goodness, but is far larger than that of capped MTA, and grows with diffuse functions.
- One exact exchange at the end removes most of it. That costs a full exchange build, still leaves more error than capped MTA, and the usual gradient formula would no longer hold.

### What follows

- **Recommended: do not build stage 1.** It would save little time by design, and the stable form loses the accuracy that was its reason.
- **Stage 2** uses the same signed sum and may have the same trouble. Its speed was the attraction, so a trial would have to show stability first.
- **Still open:** a form that is both stable and accurate. Compact, charged and open-shell molecules, density functionals and gradients were not tried. In section 3, this flow did best for the charged peptide and the helix, where capped MTA does worst, but in STO-3G only.
