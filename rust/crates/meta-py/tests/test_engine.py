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
