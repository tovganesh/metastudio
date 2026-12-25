# Benchmark geometries

Starting structures for the MTA benchmarks, downloaded unmodified on 2026-12-25.

They are **not** the geometries used in the original MTA papers, which are no longer available. Formulas (or, for 1PRB, the atom count) match the molecules in those papers. Conformations may differ, so total energies are not comparable. Optimize each structure with a stated method before using it as a benchmark.

| File | Formula | Atoms | Source | URL | SHA-256 (first 16) |
|---|---|---|---|---|---|
| `alpha-tocopherol.sdf` | C29H50O2 | 81 | PDB ligand VIV, ideal coordinates | https://files.rcsb.org/ligands/download/VIV_ideal.sdf | `57b9f8ae11cac648` |
| `taxol.sdf` | C47H51NO14 | 113 | PDB ligand TA1, ideal coordinates | https://files.rcsb.org/ligands/download/TA1_ideal.sdf | `2d7c4609811c04d9` |
| `alpha-cyclodextrin.sdf` | C36H60O30 | 126 | PDB ligand ACX, ideal coordinates | https://files.rcsb.org/ligands/download/ACX_ideal.sdf | `9c38f91f5d9011d8` |
| `folic-acid.sdf` | C19H19N7O6 | 51 | PDB ligand FOL, ideal coordinates | https://files.rcsb.org/ligands/download/FOL_ideal.sdf | `c73eb52962cf94c5` |
| `cholesterol.sdf` | C27H46O | 74 | PDB ligand CLR, ideal coordinates | https://files.rcsb.org/ligands/download/CLR_ideal.sdf | `fae6d6bf3769ef1c` |
| `beta-carotene.sdf` | C40H56 | 96 | PubChem CID 5280489, computed 3D conformer | https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/name/beta-carotene/SDF?record_type=3d | `028a02159bf3ba19` |
| `1prb.pdb` | protein | 851 | PDB entry 1PRB, minimized average NMR structure | https://files.rcsb.org/download/1PRB.pdb | `b67c0575c82058f0` |

## Still to add

| Molecule | Plan |
|---|---|
| Polyglycine, extended and alpha-helix | Generate Ac-(Gly)20-NHMe from standard backbone angles. Its formula, C43H67N21O21 with 152 atoms, matches the paper |
| Gamma-cyclodextrin | Extract from a PDB entry that contains it (for example 5MKA, to be checked), then add hydrogens |
| Water and boric acid clusters | Generate, or take from a public cluster database |
| Capreomycin | Optional. No ready-made 3D structure was found in PubChem |
