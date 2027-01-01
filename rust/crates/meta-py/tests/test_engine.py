"""The Python package against the values that the Rust tests use."""

import json
import signal
import threading
import time

import metastudio as ms
import numpy as np
import pytest

WATER = """3
water, in angstrom
O   0.000000000000  -0.075791838132   0.000000000000
H   0.866811766563   0.601435735971   0.000000000000
H  -0.866811766563   0.601435735971   0.000000000000
"""


@pytest.fixture
def water(tmp_path):
    path = tmp_path / "water.xyz"
    path.write_text(WATER)
    return path


def test_energy_and_gradient(water):
    molecule = ms.Molecule.from_file(str(water))
    assert len(molecule) == 3
    result = ms.QM(method="hf", basis="6-31g*").gradient(molecule)
    assert abs(result.energy - -75.9747482612) < 1e-7
    assert isinstance(result.gradient, np.ndarray)
    assert result.gradient.shape == (3, 3)
    assert result.gradient.dtype == np.float64
    assert abs(result.gradient[0, 1] - -0.12337522) < 1e-6
    assert abs(result.gradient[1, 0] - 0.08617364) < 1e-6
    assert result.record["basis"] == "6-31G*"
    assert result.record["energy"] == result.energy
    json.dumps(result.record)


def test_energy_only(water):
    result = ms.QM("hf", "6-31g*").energy(ms.Molecule.from_file(water))
    assert result.gradient is None
    assert abs(result.energy - -75.9747482612) < 1e-7


def test_options(water):
    cation = ms.Molecule.from_file(water, charge=1, multiplicity=2)
    assert (cation.charge, cation.multiplicity) == (1, 2)
    engine = ms.QM("pbe", "6-31G*", kind="spherical", fine_grid=True, density_fitting=True)
    record = engine.energy(cation).record
    assert record["kind"] == "spherical"
    assert record["reference"] == "unrestricted"
    assert record["grid"] == {"radial": 99, "angular": 590, "pruned": True}
    assert len(record["approximations"]) == 1


def test_failures(water, tmp_path):
    molecule = ms.Molecule.from_file(water)
    assert issubclass(ms.CalculationError, Exception)
    with pytest.raises(ms.CalculationError, match="converge"):
        ms.QM("hf", "sto-3g", max_iter=2).energy(molecule)
    with pytest.raises(ms.CalculationError, match="nonsense"):
        ms.QM("hf", "nonsense").energy(molecule)
    with pytest.raises(ms.CalculationError, match="b3lyp5"):
        ms.QM("b3lyp", "sto-3g")
    with pytest.raises(ms.CalculationError, match="none.xyz"):
        ms.Molecule.from_file(tmp_path / "none.xyz")
    with pytest.raises(ValueError, match="cartesian"):
        ms.QM("hf", "sto-3g", kind="round")


def test_other_threads_run_meanwhile(water):
    molecule = ms.Molecule.from_file(water)
    engine = ms.QM("pbe0", "cc-pvtz", fine_grid=True)
    span = []

    def work():
        start = time.perf_counter()
        engine.gradient(molecule)
        span.extend([start, time.perf_counter()])

    worker = threading.Thread(target=work)
    ticks = []
    worker.start()
    while worker.is_alive():
        ticks.append(time.perf_counter())
        time.sleep(0.001)
    during = [t for t in ticks if span[0] < t < span[1]]
    # With the lock held there would be no tick until the end.
    assert len(during) > 10
    assert max(np.diff(during)) < 0.5 * (span[1] - span[0])


def test_molecule_contents_and_files(water, tmp_path):
    molecule = ms.Molecule.from_file(water)
    assert molecule.symbols == ["O", "H", "H"]
    assert molecule.positions.shape == (3, 3)
    assert abs(molecule.positions[1, 0] - 0.866811766563) < 1e-11
    molecule.to_file(tmp_path / "copy.xyz")
    copy = ms.Molecule.from_file(tmp_path / "copy.xyz")
    assert np.abs(copy.positions - molecule.positions).max() < 1e-11
    with pytest.raises(ms.CalculationError, match="xyz"):
        molecule.to_file(tmp_path / "copy.sdf")
    with pytest.raises(ms.CalculationError, match="none"):
        molecule.to_file(tmp_path / "none" / "copy.xyz")


def test_optimization(water, tmp_path):
    molecule = ms.Molecule.from_file(water)
    engine = ms.QM("hf", "sto-3g")
    result = engine.optimize(molecule)
    # The command's tests have the same value.
    assert abs(result.energy - -74.9659012) < 1e-6
    assert result.steps > 2
    assert result.molecule.positions.shape == (3, 3)
    assert result.record["energy"] == result.energy
    assert np.abs(result.record["gradient"]).max() < 4.5e-4
    assert abs(engine.energy(result.molecule).energy - result.energy) < 1e-8
    assert list(tmp_path.iterdir()) == [water]


def test_optimization_that_is_continued(water, tmp_path):
    molecule = ms.Molecule.from_file(water)
    engine = ms.QM("hf", "sto-3g")
    history = tmp_path / "water.jsonl"
    with pytest.raises(ms.CalculationError, match="2 steps"):
        engine.optimize(molecule, history=history, max_steps=2)
    with pytest.raises(ms.CalculationError, match="exists"):
        engine.optimize(molecule, history=history)
    result = engine.optimize(molecule, history=history, resume=True)
    assert result.steps == engine.optimize(molecule).steps
    assert len(history.read_text().splitlines()) == result.steps + 1
    with pytest.raises(ValueError, match="history"):
        engine.optimize(molecule, resume=True)


def test_an_optimization_can_be_interrupted(water):
    molecule = ms.Molecule.from_file(water)
    engine = ms.QM("pbe0", "cc-pvtz", fine_grid=True)
    # As Ctrl-C does.
    threading.Timer(0.3, signal.raise_signal, [signal.SIGINT]).start()
    with pytest.raises(KeyboardInterrupt):
        engine.optimize(molecule)


@pytest.fixture
def hexane(tmp_path):
    """Straight, with 20 atoms."""
    up = [-1, 1, -1, 1, -1, 1]
    carbons = [(1.2684 * k, 0, 0.4278 * up[k]) for k in range(6)]
    atoms = [("C", *c) for c in carbons]
    for k, (x, _, z) in enumerate(carbons):
        atoms += [("H", x, y, z + 0.63 * up[k]) for y in (0.89, -0.89)]
    for k, side in ((0, -1), (5, 1)):
        x, _, z = carbons[k]
        atoms.append(("H", x + 0.9037 * side, 0, z - 0.6095 * up[k]))
    path = tmp_path / "hexane.xyz"
    path.write_text("20\n\n" + "".join("{} {} {} {}\n".format(*a) for a in atoms))
    return ms.Molecule.from_file(path)


def test_fragments(hexane, tmp_path):
    engine = ms.QM("hf", "sto-3g")
    full = engine.gradient(hexane)
    result = ms.MTA(engine, goodness=3.0, max_atoms=16).gradient(hexane)
    assert 0 < abs(result.energy - full.energy) < 1e-3
    assert result.gradient.shape == (20, 3)
    assert np.abs(result.gradient - full.gradient).max() < 1e-3
    assert "MTA hf/sto-3g" in repr(result)
    terms = result.record["terms"]
    assert abs(sum(t["coefficient"] * t["energy"] for t in terms) - result.energy) < 1e-9

    fragments = ms.fragment(hexane, goodness=3.0, max_atoms=16)
    assert fragments["fragments"] == result.record["fragments"]
    path = tmp_path / "fragments.json"
    path.write_text(json.dumps(fragments), encoding="utf-8")
    for given in (fragments, path, str(path)):
        again = ms.MTA(engine, fragments=given, workers=2).energy(hexane)
        assert again.gradient is None
        assert abs(again.energy - result.energy) < 1e-8


def test_fragments_that_are_refused(hexane):
    engine = ms.QM("hf", "sto-3g")
    with pytest.raises(ValueError, match="either"):
        ms.MTA(engine, goodness=3.0, fragments={})
    with pytest.raises(ValueError, match="from 1"):
        ms.MTA(engine, radical_atoms=[0])
    with pytest.raises(ms.CalculationError, match="fragments in the file"):
        ms.MTA(engine, fragments={}).energy(hexane)
    with pytest.raises(ms.CalculationError, match="none.json"):
        ms.MTA(engine, fragments="none.json")
    with pytest.raises(ms.CalculationError, match="multiplicity"):
        ms.MTA(engine, radical_atoms=[1]).energy(hexane)
    with pytest.raises(ms.CalculationError, match="density fitting"):
        ms.MTA(ms.QM("hf", "sto-3g", density_fitting=True)).gradient(hexane)
    with pytest.raises(ms.CalculationError, match="allow at least"):
        ms.fragment(hexane, max_atoms=5)


def test_fragments_can_be_interrupted(hexane):
    model = ms.MTA(ms.QM("pbe0", "6-31g*"), goodness=2.0, max_atoms=13)
    threading.Timer(0.2, signal.raise_signal, [signal.SIGINT]).start()
    with pytest.raises(KeyboardInterrupt):
        model.gradient(hexane)


def test_optimization_with_fragments(hexane, tmp_path):
    model = ms.MTA(ms.QM("hf", "sto-3g"), goodness=3.0, max_atoms=16)
    result = model.optimize(hexane)
    assert np.abs(result.record["gradient"]).max() < 4.5e-4
    assert result.record["energy"] == result.energy
    assert "MTA hf/sto-3g" in repr(result)
    full = ms.QM("hf", "sto-3g").energy(result.molecule)
    assert abs(result.energy - full.energy) < 1e-3

    history = tmp_path / "hexane.jsonl"
    with pytest.raises(ms.CalculationError, match="2 steps"):
        model.optimize(hexane, history=history, max_steps=2)
    other = ms.MTA(ms.QM("hf", "sto-3g"), goodness=3.1, max_atoms=16)
    with pytest.raises(ms.CalculationError, match="R-goodness 3 Å"):
        other.optimize(hexane, history=history, resume=True)
    again = model.optimize(hexane, history=history, resume=True)
    assert again.steps == result.steps
    assert abs(again.energy - result.energy) < 1e-7
    with pytest.raises(ValueError, match="history"):
        model.optimize(hexane, resume=True)


def test_an_optimization_with_fragments_can_be_interrupted(hexane):
    model = ms.MTA(ms.QM("pbe0", "6-31g*"), goodness=2.0, max_atoms=13)
    threading.Timer(0.2, signal.raise_signal, [signal.SIGINT]).start()
    with pytest.raises(KeyboardInterrupt):
        model.optimize(hexane)


def test_frequencies(water):
    engine = ms.QM("hf", "6-31g*")
    molecule = engine.optimize(ms.Molecule.from_file(water)).molecule
    result = engine.frequencies(molecule)
    # PySCF at its own minimum.
    assert np.abs(result.wavenumbers - [1826.55, 4070.46, 4188.70]).max() < 5
    assert result.modes.shape == (3, 3, 3)
    assert abs(result.zero_point_energy - 0.5 * result.wavenumbers.sum() / 219474.63) < 1e-9
    assert abs(result.energy - engine.energy(molecule).energy) < 1e-7
    assert result.record["warnings"] == []
    assert result.record["calculation"]["energy"] == result.energy
    assert "hf/6-31G*" in repr(result)

    fragments = ms.MTA(engine).frequencies(molecule)
    assert np.abs(fragments.wavenumbers - result.wavenumbers).max() < 0.5
    assert "MTA hf/6-31g*" in repr(fragments)
    stretched = ms.QM("hf", "sto-3g").frequencies(ms.Molecule.from_file(water))
    assert "not optimized" in stretched.record["warnings"][0]
    with pytest.raises(ms.CalculationError, match="density fitting"):
        ms.QM("hf", "sto-3g", density_fitting=True).frequencies(molecule)


def test_frequencies_of_an_atom(tmp_path):
    path = tmp_path / "helium.xyz"
    path.write_text("1\n\nHe 0 0 0\n")
    result = ms.QM("hf", "sto-3g").frequencies(ms.Molecule.from_file(path))
    assert result.wavenumbers.shape == (0,)
    assert result.modes.shape == (0, 1, 3)


def test_frequencies_can_be_interrupted(hexane):
    engine = ms.QM("hf", "sto-3g")
    for model in (engine, ms.MTA(engine, goodness=3.0, max_atoms=16)):
        threading.Timer(1.5, signal.raise_signal, [signal.SIGINT]).start()
        start = time.perf_counter()
        with pytest.raises(KeyboardInterrupt):
            model.frequencies(hexane)
        assert time.perf_counter() - start < 30
