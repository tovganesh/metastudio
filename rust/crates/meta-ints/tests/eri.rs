//! The fast two-electron integrals against the slow, independent ones.

mod common;

use std::collections::HashMap;

use common::{Random, size, water};
use meta_basis::AngularKind::{self, Cartesian, Spherical};
use meta_basis::{BasisSet, Shell};
use meta_ints::{EriEngine, ShellPairs, SimdLevel, oracle, simd_level};

const CUTOFF: f64 = 1e-14;

/// Angular momenta of the four shells.
type Class = [u8; 4];

/// Shells a, b, c and d of one quartet after the other.
fn random_quartets(random: &mut Random, class: Class, count: usize) -> Vec<Shell> {
    (0..count * 4)
        .map(|i| {
            let center = random.center();
            random.shell(class[i % 4], center)
        })
        .collect()
}

/// Blocks of the quartets that `shells` lists four at a time, computed as one batch.
///
/// A pair whose primitives are all negligible is not stored; its blocks are zero.
fn batch(
    shells: &[Shell],
    kind: AngularKind,
    cutoff: f64,
    prepare: impl Fn(EriEngine) -> EriEngine,
) -> Vec<Vec<f64>> {
    let basis = BasisSet::from_shells(shells.to_vec(), kind);
    let pairs = ShellPairs::new(&basis, cutoff);
    let place: HashMap<(usize, usize), u32> = (0..pairs.len())
        .map(|i| (pairs.pair(i), i as u32))
        .collect();
    // Pairs are stored with the higher angular momentum first.
    let find = |a: usize, b: usize| place.get(&(a, b)).or_else(|| place.get(&(b, a)));

    let mut blocks: Vec<Vec<f64>> = shells
        .chunks(4)
        .map(|q| vec![0.0; q.iter().map(|s| size(s.l, kind)).product()])
        .collect();
    let mut wanted = Vec::new();
    let mut quartets = Vec::new();
    for q in 0..blocks.len() {
        if let (Some(&ab), Some(&cd)) = (find(4 * q, 4 * q + 1), find(4 * q + 2, 4 * q + 3)) {
            wanted.push(q);
            quartets.push((ab, cd));
        }
    }
    let mut calls = 0;
    prepare(EriEngine::new(&basis)).batch(&pairs, &quartets, &mut |index, block| {
        calls += 1;
        let q = wanted[index];
        let (ab, cd) = quartets[index];
        let swap_ab = pairs.pair(ab as usize).0 != 4 * q;
        let swap_cd = pairs.pair(cd as usize).0 != 4 * q + 2;
        let n = [0, 1, 2, 3].map(|i| size(shells[4 * q + i].l, kind));
        assert_eq!(block.len(), n.iter().product::<usize>());
        for i in 0..block.len() {
            let (a, b) = (i / (n[1] * n[2] * n[3]), i / (n[2] * n[3]) % n[1]);
            let (c, d) = (i / n[3] % n[2], i % n[3]);
            let row = if swap_ab { b * n[0] + a } else { a * n[1] + b };
            let column = if swap_cd { d * n[2] + c } else { c * n[3] + d };
            blocks[q][i] = block[row * n[2] * n[3] + column];
        }
    });
    assert_eq!(calls, quartets.len(), "one call per quartet");
    blocks
}

/// Largest difference, absolute up to 1 and relative above.
fn error(a: &[f64], b: &[f64]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs() / b.abs().max(1.0))
        // f64::max would drop a NaN.
        .fold(0.0, |worst, e| if e <= worst { worst } else { e })
}

fn slow(q: &[Shell], kind: AngularKind) -> Vec<f64> {
    oracle::eri(&q[0], &q[1], &q[2], &q[3], kind)
}

fn check_against_oracle(shells: &[Shell], prepare: impl Fn(EriEngine) -> EriEngine) {
    for kind in [Cartesian, Spherical] {
        let blocks = batch(shells, kind, CUTOFF, &prepare);
        for (block, quartet) in blocks.iter().zip(shells.chunks(4)) {
            let class: Vec<u8> = quartet.iter().map(|s| s.l).collect();
            let error = error(block, &slow(quartet, kind));
            assert!(error <= 1e-12, "{class:?} {kind:?}: {error:e}");
        }
    }
}

/// Every class with la ≥ lb, lc ≥ ld and ab ≥ cd, up to `highest`.
fn classes(highest: u8) -> Vec<Class> {
    let pairs: Vec<(u8, u8)> = (0..=highest)
        .flat_map(|a| (0..=a).map(move |b| (a, b)))
        .collect();
    let mut classes = Vec::new();
    for (i, &(a, b)) in pairs.iter().enumerate() {
        for &(c, d) in &pairs[..=i] {
            classes.push([a, b, c, d]);
        }
    }
    classes
}

#[test]
fn all_sp_d_classes_match_oracle() {
    let classes = classes(2);
    assert_eq!(classes.len(), 21);
    let mut random = Random(11);
    for class in classes {
        for _ in 0..4 {
            check_against_oracle(&random_quartets(&mut random, class, 5), |e| e);
        }
    }
}

#[test]
fn f_and_g_classes_match_oracle() {
    let mut random = Random(12);
    for class in [
        [3, 0, 0, 0],
        [3, 1, 1, 0],
        [3, 2, 2, 1],
        [3, 3, 2, 2],
        [4, 0, 1, 1],
        [4, 1, 3, 0],
        [4, 2, 1, 0],
    ] {
        check_against_oracle(&random_quartets(&mut random, class, 2), |e| e);
    }
}

#[test]
#[ignore = "slow: every class up to (gg|gg)"]
fn every_class_matches_oracle() {
    let mut random = Random(13);
    for class in classes(4) {
        check_against_oracle(&random_quartets(&mut random, class, 2), |e| e);
    }
}

#[test]
fn water_in_a_real_basis() {
    // Every quartet of a molecule, batched by class the way a Fock build does it.
    let basis = BasisSet::load("6-31G*", &water(), Some(Spherical)).unwrap();
    let pairs = ShellPairs::new(&basis, CUTOFF);
    assert_eq!(
        pairs.len(),
        basis.shells().len() * (basis.shells().len() + 1) / 2
    );
    let shell = |i: usize| &basis.shells()[i];
    let mut batches: HashMap<Class, Vec<(u32, u32)>> = HashMap::new();
    for i in 0..pairs.len() {
        for j in 0..=i {
            let ((a, b), (c, d)) = (pairs.pair(i), pairs.pair(j));
            let class = [a, b, c, d].map(|i| shell(i).l);
            let batch = batches.entry(class).or_default();
            batch.push((i as u32, j as u32));
        }
    }
    let mut engine = EriEngine::new(&basis);
    for (class, quartets) in batches {
        engine.batch(&pairs, &quartets, &mut |index, block| {
            let (ab, cd) = quartets[index];
            let ((a, b), (c, d)) = (pairs.pair(ab as usize), pairs.pair(cd as usize));
            let expected = oracle::eri(shell(a), shell(b), shell(c), shell(d), Spherical);
            let error = error(block, &expected);
            assert!(error <= 1e-12, "{class:?}: {error:e}");
        });
    }
}

#[test]
fn shells_in_any_order() {
    // The engine sorts shells and pairs by angular momentum; the caller's order must survive.
    let mut random = Random(14);
    for class in [
        [0, 1, 2, 1],
        [0, 0, 1, 1],
        [1, 2, 2, 2],
        [0, 3, 1, 2],
        [1, 1, 3, 3],
    ] {
        check_against_oracle(&random_quartets(&mut random, class, 3), |e| e);
    }
}

#[test]
fn hgp_and_rys_agree() {
    let mut random = Random(15);
    for class in classes(2) {
        let shells = random_quartets(&mut random, class, 6);
        for kind in [Cartesian, Spherical] {
            let hgp = batch(&shells, kind, CUTOFF, |e| e);
            let rys = batch(&shells, kind, CUTOFF, EriEngine::rys_only);
            for (hgp, rys) in hgp.iter().zip(&rys) {
                let error = error(hgp, rys);
                assert!(error <= 1e-12, "{class:?} {kind:?}: {error:e}");
            }
        }
    }
}

#[test]
fn every_simd_level_agrees() {
    let mut random = Random(16);
    let mut all = classes(2);
    all.extend([[3, 0, 1, 1], [3, 2, 1, 0], [4, 1, 2, 0]]);
    for class in all {
        let shells = random_quartets(&mut random, class, 7);
        let run = |level| batch(&shells, Spherical, CUTOFF, |e| e.with_simd_level(level));
        for (portable, detected) in run(SimdLevel::Portable).iter().zip(&run(simd_level())) {
            let error = error(detected, portable);
            assert!(error <= 1e-13, "{class:?}: {error:e}");
        }
    }
}

#[test]
fn padded_batches() {
    // Different numbers of primitives meet in one batch, and the last batch is not full.
    let mut random = Random(17);
    for class in [[0, 0, 0, 0], [1, 0, 1, 1], [2, 1, 2, 0], [3, 1, 1, 0]] {
        for count in 1..=9 {
            check_against_oracle(&random_quartets(&mut random, class, count), |e| e);
        }
    }
}

#[test]
fn shared_centers() {
    let mut random = Random(18);
    for class in [
        [0, 0, 0, 0],
        [1, 1, 1, 1],
        [2, 1, 2, 1],
        [2, 2, 2, 2],
        [3, 2, 1, 1],
    ] {
        // (aa|aa), (aa|bb), (ab|ab) and (ab|bb).
        for pattern in [[0, 0, 0, 0], [0, 0, 1, 1], [0, 1, 0, 1], [0, 1, 1, 1]] {
            let centers = [random.center(), random.center()];
            let mut shells = random_quartets(&mut random, class, 1);
            for (shell, i) in shells.iter_mut().zip(pattern) {
                shell.center = centers[i];
            }
            check_against_oracle(&shells, |e| e);
        }
    }
}

#[test]
fn tight_second_centers() {
    // The charge sits close to D. Building all powers on C, to move them over later, would
    // subtract large numbers from each other.
    let shell = |l, center, exponent: f64| {
        let mut shell = Shell {
            atom: 0,
            l,
            center,
            exps: vec![exponent],
            coefs: vec![1.0],
            offset: 0,
        };
        shell.coefs[0] /= oracle::overlap(&shell, &shell, Cartesian)[0].sqrt();
        shell
    };
    for (first, last) in [(4, 3), (3, 3), (2, 2)] {
        let shells = [
            shell(first, [2.9476, 2.3545, 0.9878], 13.2),
            shell(first, [0.9229, 0.8892, 0.9880], 0.79),
            shell(first, [1.0954, 1.4260, 3.1603], 1.1),
            shell(last, [0.8989, 0.4871, 2.0401], 32.8),
        ];
        let block = &batch(&shells, Cartesian, CUTOFF, |e| e)[0];
        let error = error(block, &slow(&shells, Cartesian));
        assert!(error <= 1e-14, "l = {first} and {last}: {error:e}");
    }
}

#[test]
fn distant_charges() {
    // T far beyond the tables, where a pair looks like a point to the other.
    let mut random = Random(19);
    for class in [[0, 0, 0, 0], [2, 1, 1, 0], [2, 2, 2, 2], [3, 3, 3, 1]] {
        let mut shells = random_quartets(&mut random, class, 1);
        shells[1].center = shells[0].center;
        shells[3].center = shells[2].center;
        for shell in &mut shells[2..] {
            shell.center[0] += 300.0;
        }
        check_against_oracle(&shells, |e| e);
    }
}

#[test]
fn schwarz_is_a_bound() {
    let mut random = Random(20);
    for class in [
        [0, 0, 0, 0],
        [1, 0, 1, 1],
        [2, 1, 2, 2],
        [2, 2, 1, 1],
        [3, 1, 1, 0],
    ] {
        for kind in [Cartesian, Spherical] {
            let shells = random_quartets(&mut random, class, 5);
            let basis = BasisSet::from_shells(shells, kind);
            let pairs = ShellPairs::new(&basis, CUTOFF);
            assert_eq!(pairs.schwarz().len(), pairs.len());
            let l = |i: u32| {
                let (a, b) = pairs.pair(i as usize);
                (basis.shells()[a].l, basis.shells()[b].l)
            };
            let bra: Vec<u32> = (0..pairs.len() as u32)
                .filter(|&i| l(i) == (class[0], class[1]))
                .collect();
            let ket: Vec<u32> = (0..pairs.len() as u32)
                .filter(|&i| l(i) == (class[2].max(class[3]), class[2].min(class[3])))
                .collect();
            let quartets: Vec<(u32, u32)> = bra
                .iter()
                .flat_map(|&ab| ket.iter().map(move |&cd| (ab, cd)))
                .collect();
            assert!(!quartets.is_empty());
            let mut tightest: f64 = 0.0;
            EriEngine::new(&basis).batch(&pairs, &quartets, &mut |index, block| {
                let (ab, cd) = quartets[index];
                let bound = pairs.schwarz()[ab as usize] * pairs.schwarz()[cd as usize];
                let largest = block.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
                assert!(
                    largest <= bound * (1.0 + 1e-12) + 1e-14,
                    "{largest} {bound}"
                );
                tightest = tightest.max(largest / bound);
            });
            // The bound must also be of the right size, not merely large.
            assert!(tightest > 0.3, "{class:?}: {tightest}");
        }
    }
}

#[test]
fn negligible_primitives_are_removed() {
    let mut random = Random(21);
    let mut shells = random_quartets(&mut random, [0, 0, 0, 0], 1);
    shells[0].center = [0.0; 3];
    shells[1].center = [60.0, 0.0, 0.0];
    let basis = BasisSet::from_shells(shells, Cartesian);
    let pairs = ShellPairs::new(&basis, CUTOFF);
    let stored: Vec<_> = (0..pairs.len()).map(|i| pairs.pair(i)).collect();
    assert!(!stored.contains(&(0, 1)) && !stored.contains(&(1, 0)));
    assert!(stored.contains(&(0, 0)) && stored.contains(&(1, 1)));
}

#[test]
#[should_panic(expected = "one class")]
fn mixed_classes_are_refused() {
    let mut random = Random(22);
    let shells = random_quartets(&mut random, [1, 0, 0, 0], 1);
    let basis = BasisSet::from_shells(shells, Cartesian);
    let pairs = ShellPairs::new(&basis, CUTOFF);
    let quartets: Vec<_> = (0..pairs.len() as u32).map(|i| (i, i)).collect();
    EriEngine::new(&basis).batch(&pairs, &quartets, &mut |_, _| {});
}

/// A function that is 1 everywhere turns four-center integrals into three- and two-center ones.
#[test]
fn single_shells() {
    let mut random = Random(77);
    let one = Shell {
        atom: 0,
        l: 0,
        center: [0.0; 3],
        exps: vec![0.0],
        coefs: vec![1.0],
        offset: 0,
    };
    for kind in [Cartesian, Spherical] {
        let mut shells = |momenta: &[u8]| -> BasisSet {
            let shells = momenta.iter().map(|&l| {
                let center = random.center();
                random.shell(l, center)
            });
            BasisSet::from_shells(shells.collect(), kind)
        };
        let fitting = shells(&[2, 0, 4, 1, 3, 0, 4]);
        let basis = shells(&[0, 1, 2, 3, 1]);
        let singles = ShellPairs::single(&fitting, CUTOFF);
        let pairs = ShellPairs::new(&basis, CUTOFF);
        assert_eq!(singles.len(), fitting.shells().len());
        let mut engine = EriEngine::new(&basis);
        let mut check = |others: &ShellPairs, shells: &BasisSet, alone: bool| {
            for i in 0..singles.len() {
                let (p, _) = singles.pair(i);
                for j in 0..others.len() {
                    let (a, b) = others.pair(j);
                    let ket = [
                        &shells.shells()[a],
                        if alone { &one } else { &shells.shells()[b] },
                    ];
                    let exact = oracle::eri(&fitting.shells()[p], &one, ket[0], ket[1], kind);
                    let bound = singles.schwarz()[i] * others.schwarz()[j];
                    assert!(
                        exact
                            .iter()
                            .all(|x| x.abs() <= bound * (1.0 + 1e-9) + 1e-12)
                    );
                    let quartet = [(i as u32, j as u32)];
                    engine.batch_between(&singles, others, &quartet, &mut |_, block| {
                        assert!(error(block, &exact) < 1e-12, "{p} {a} {b} {kind:?}");
                    });
                }
            }
        };
        check(&pairs, &basis, false);
        check(&singles, &fitting, true);
    }
}
