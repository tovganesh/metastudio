"""Make acetyl-(glycine)n-NH-methyl from standard bond lengths and angles, as a chain and a helix.

Usage: python polyglycine.py [output folder]

The geometries are for benchmarks. They are not optimized. Every file is checked before it is
written: formula, bond lengths and the closest contacts.
"""

import collections
import itertools
import math
import pathlib
import sys

RESIDUES = 20
# phi and psi in degrees. The peptide bonds are trans.
SHAPES = {"extended": (-180.0, 180.0), "helix": (-57.0, -47.0)}
FORMULA = {"C": 43, "H": 67, "N": 21, "O": 21}

# In ångström, with the range each kind of bond must be in. No other two atoms may be closer than
# the shortest contact.
BONDS = {"CC": (1.50, 1.54), "CN": (1.32, 1.47), "CO": (1.22, 1.24), "CH": (1.08, 1.10),
         "HN": (1.00, 1.02)}  # fmt: skip
CONTACT = 1.6
# Atoms of different residues that are not neighbours.
FAR_CONTACT = 1.9


def minus(a, b):
    return [x - y for x, y in zip(a, b)]


def cross(a, b):
    return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]


def unit(a):
    length = math.hypot(*a)
    return [x / length for x in a]


def place(a, b, c, distance, angle, dihedral):
    """The point at this distance from c, angle to b and dihedral angle to a, in degrees."""
    angle, dihedral = math.radians(angle), math.radians(dihedral)
    axis = unit(minus(c, b))
    normal = unit(cross(minus(b, a), axis))
    side = cross(normal, axis)
    along = -distance * math.cos(angle)
    across = distance * math.sin(angle)
    return [
        c[k] + along * axis[k]
        + across * (math.cos(dihedral) * side[k] + math.sin(dihedral) * normal[k])
        for k in range(3)
    ]  # fmt: skip


def polyglycine(n, phi, psi):
    """Atoms as (element, position, residue); the caps are residues 0 and n + 1."""
    alpha, carbonyl, above = [0.0, 0.0, 0.0], [1.52, 0.0, 0.0], [0.0, 1.0, 0.0]
    nitrogen = place(above, alpha, carbonyl, 1.335, 116.0, 180.0)
    atoms = [
        ("C", alpha, 0),
        ("C", carbonyl, 0),
        ("O", place(above, alpha, carbonyl, 1.23, 121.0, 0.0), 0),
    ]
    for turn in (60.0, 180.0, 300.0):
        atoms.append(("H", place(nitrogen, carbonyl, alpha, 1.09, 109.5, turn), 0))
    for k in range(1, n + 1):
        a = place(alpha, carbonyl, nitrogen, 1.46, 122.0, 180.0)
        c = place(carbonyl, nitrogen, a, 1.525, 111.0, phi)
        atoms.append(("N", nitrogen, k))
        atoms.append(("H", place(alpha, carbonyl, nitrogen, 1.01, 119.0, 0.0), k))
        atoms.append(("C", a, k))
        for turn in (120.0, -120.0):
            atoms.append(("H", place(carbonyl, nitrogen, a, 1.09, 109.5, phi + turn), k))
        atoms.append(("C", c, k))
        atoms.append(("O", place(nitrogen, a, c, 1.23, 120.5, psi + 180.0), k))
        alpha, carbonyl, nitrogen = a, c, place(nitrogen, a, c, 1.335, 116.5, psi)
    methyl = place(alpha, carbonyl, nitrogen, 1.45, 122.0, 180.0)
    atoms.append(("N", nitrogen, n + 1))
    atoms.append(("H", place(alpha, carbonyl, nitrogen, 1.01, 119.0, 0.0), n + 1))
    atoms.append(("C", methyl, n + 1))
    for turn in (60.0, 180.0, 300.0):
        atoms.append(("H", place(carbonyl, nitrogen, methyl, 1.09, 109.5, turn), n + 1))
    return atoms


def check(atoms):
    """Stops with the reason if this is not the molecule it should be."""
    formula = dict(collections.Counter(symbol for symbol, _, _ in atoms))
    assert formula == FORMULA, formula
    bonds = 0
    closest = math.inf
    for (i, (s, p, k)), (j, (t, q, l)) in itertools.combinations(enumerate(atoms, 1), 2):
        distance = math.dist(p, q)
        name = f"atoms {i} {s} and {j} {t}: {distance:.3f} Å"
        low, high = BONDS.get("".join(sorted(s + t)), (0.0, 0.0))
        if low <= distance <= high:
            bonds += 1
            continue
        assert distance > CONTACT, name
        if abs(k - l) > 1:
            assert distance > FAR_CONTACT, name
            closest = min(closest, distance)
    # A molecule without rings.
    assert bonds == len(atoms) - 1, bonds
    return closest


def main():
    folder = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else ".")
    for shape, (phi, psi) in SHAPES.items():
        atoms = polyglycine(RESIDUES, phi, psi)
        closest = check(atoms)
        lines = [
            str(len(atoms)),
            f"Ac-(Gly){RESIDUES}-NHMe, phi {phi:g}, psi {psi:g}, standard bonds, not optimized",
        ]
        lines += [f"{s:2} {x:13.8f} {y:13.8f} {z:13.8f}" for s, (x, y, z), _ in atoms]
        path = folder / f"polyglycine-{shape}.xyz"
        path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
        length = math.dist(atoms[0][1], atoms[-4][1])
        print(f"{path.name}: {length:.1f} Å long, closest residues {closest:.2f} Å apart")


if __name__ == "__main__":
    main()
