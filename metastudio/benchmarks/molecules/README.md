# Benchmark geometries

Structures for the MTA benchmarks: starting structures downloaded unmodified on 2026-12-25, two generated chains, and optimized geometries in `optimized`.

They are **not** the geometries used in the original MTA papers, which are no longer available. Formulas (or, for 1PRB, the atom count) match the molecules in those papers. Conformations may differ, so total energies are not comparable. Use the optimized geometries and the generated chains as benchmarks, not the downloaded files.

| File | Formula | Atoms | Source | URL | SHA-256 (first 16) |
|---|---|---|---|---|---|
| `alpha-tocopherol.sdf` | C29H50O2 | 81 | PDB ligand VIV, ideal coordinates | https://files.rcsb.org/ligands/download/VIV_ideal.sdf | `57b9f8ae11cac648` |
| `taxol.sdf` | C47H51NO14 | 113 | PDB ligand TA1, ideal coordinates | https://files.rcsb.org/ligands/download/TA1_ideal.sdf | `2d7c4609811c04d9` |
| `alpha-cyclodextrin.sdf` | C36H60O30 | 126 | PDB ligand ACX, ideal coordinates | https://files.rcsb.org/ligands/download/ACX_ideal.sdf | `9c38f91f5d9011d8` |
| `folic-acid.sdf` | C19H19N7O6 | 51 | PDB ligand FOL, ideal coordinates | https://files.rcsb.org/ligands/download/FOL_ideal.sdf | `c73eb52962cf94c5` |
| `cholesterol.sdf` | C27H46O | 74 | PDB ligand CLR, ideal coordinates | https://files.rcsb.org/ligands/download/CLR_ideal.sdf | `fae6d6bf3769ef1c` |
| `beta-carotene.sdf` | C40H56 | 96 | PubChem CID 5280489, computed 3D conformer | https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/name/beta-carotene/SDF?record_type=3d | `028a02159bf3ba19` |
| `1prb.pdb` | protein | 851 | PDB entry 1PRB, minimized average NMR structure | https://files.rcsb.org/download/1PRB.pdb | `b67c0575c82058f0` |

## Generated

Ac-(Gly)20-NHMe, C43H67N21O21, 152 atoms, from standard bond lengths and angles with flat, trans peptide bonds. The geometries are used as generated: an α-helix in vacuum may not stay one when it is optimized.

| File | φ, ψ | Length | SHA-256 (first 16) |
|---|---|---|---|
| `polyglycine-extended.xyz` | −180°, 180° | 76.7 Å | `ca52f342ba4da143` |
| `polyglycine-helix.xyz` | −57°, −47° | 32.8 Å | `70b133a5de3e1db5` |

From the git root:

```
python rust/tools/reference/polyglycine.py metastudio/benchmarks/molecules
```

The script checks the formula, the bond lengths and the closest contacts before it writes a file.

## Optimized

Converged at HF/STO-3G from the starting structures above, with `metastudio optimize` and its default limits. The atoms are in the same order as in the starting structures. Bonds and the handedness of every carbon are unchanged.

| File | Method | Steps | Energy in hartree | SHA-256 (first 16) |
|---|---|---|---|---|
| `optimized/alpha-tocopherol.xyz` | in full | 32 | −1261.77879194 | `60895396ec9174d2` |
| `optimized/taxol.xyz` | MTA at 4 Å | 75 | −2875.29570099 | `a40e93a92df32355` |
| `optimized/alpha-cyclodextrin.xyz` | in full | 99 | −3597.06077242 | `781d17cf178b30ff` |
| `optimized/folic-acid.xyz` | in full | 50 | −1540.97321873 | `0c520fc40b4979f4` |
| `optimized/cholesterol.xyz` | in full | 20 | −1110.80929493 | `e01203e9c2bf5a29` |
| `optimized/beta-carotene.xyz` | in full | 43 | −1528.70508587 | `505cfb7cab852860` |

In full:

```
metastudio optimize NAME.sdf --method hf --basis sto-3g --max-steps 300
```

Taxol was not converged in full after an hour, so it was optimized with MTA, and its energy is an MTA energy:

```
metastudio optimize taxol.sdf --method hf --basis sto-3g --mta 4 --max-steps 300
```

A full HF/STO-3G calculation at that geometry gives −2875.29583920 hartree, 0.14 millihartree lower. Its largest gradient component is 2.7e-4 hartree/bohr, so the geometry is close to a minimum of the full calculation but not converged to one.

Another processor or number of threads can change the last digits, and with them the checksum.

## Still to add

| Molecule | Plan |
|---|---|
| Gamma-cyclodextrin | Extract from a PDB entry that contains it (for example 5MKA, to be checked), then add hydrogens |
| Water and boric acid clusters | Generate, or take from a public cluster database |
| Capreomycin | Optional. No ready-made 3D structure was found in PubChem |
