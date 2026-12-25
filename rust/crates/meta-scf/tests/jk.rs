//! Coulomb and exchange matrices.

mod common;

use common::{WATER, largest_difference, molecule, random_symmetric, water};
use faer::Mat;
use meta_basis::AngularKind::{Cartesian, Spherical};
use meta_basis::BasisSet;
use meta_ints::oracle;
use meta_scf::{JkBuilder, JkThresholds};

/// J and K from every element of the integral tensor, by the definition.
fn by_definition(basis: &BasisSet, density: &Mat<f64>) -> (Mat<f64>, Mat<f64>) {
    let n = basis.len();
    let shells = basis.shells();
    let end = |i: usize| shells.get(i + 1).map_or(n, |s| s.offset);
    let mut eri = vec![0.0; n * n * n * n];
    for a in 0..shells.len() {
        for b in 0..=a {
            for c in 0..=a {
                for d in 0..=c {
                    let quartet = [a, b, c, d];
                    let [sa, sb, sc, sd] = quartet.map(|i| &shells[i]);
                    let mut block = oracle::eri(sa, sb, sc, sd, basis.kind()).into_iter();
                    for i in sa.offset..end(a) {
                        for j in sb.offset..end(b) {
                            for k in sc.offset..end(c) {
                                for l in sd.offset..end(d) {
                                    let value = block.next().unwrap();
                                    for (p, q) in [(i, j), (j, i)] {
                                        for (r, s) in [(k, l), (l, k)] {
                                            eri[((p * n + q) * n + r) * n + s] = value;
                                            eri[((r * n + s) * n + p) * n + q] = value;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let (mut j, mut k) = (Mat::zeros(n, n), Mat::zeros(n, n));
    for m in 0..n {
        for v in 0..n {
            for l in 0..n {
                for s in 0..n {
                    j[(m, v)] += density[(l, s)] * eri[((m * n + v) * n + l) * n + s];
                    k[(m, v)] += density[(l, s)] * eri[((m * n + l) * n + v) * n + s];
                }
            }
        }
    }
    (j, k)
}

fn build(basis: &BasisSet, density: &Mat<f64>) -> (Mat<f64>, Mat<f64>) {
    let builder = JkBuilder::new(basis, JkThresholds::default());
    let (j, k) = builder.build(&[density.as_ref()], true).remove(0);
    (j, k.unwrap())
}

#[test]
fn matches_the_definition() {
    for kind in [Cartesian, Spherical] {
        let basis = BasisSet::load("6-31G*", &water(), Some(kind)).unwrap();
        let density = random_symmetric(basis.len(), 7);
        let (j, k) = build(&basis, &density);
        let (exact_j, exact_k) = by_definition(&basis, &density);
        assert!(largest_difference(&j, &exact_j) <= 1e-10);
        assert!(largest_difference(&k, &exact_k) <= 1e-10);
    }
}

#[test]
fn two_densities_at_once() {
    let basis = BasisSet::load("cc-pVTZ", &water(), None).unwrap();
    let densities = [3, 4].map(|seed| random_symmetric(basis.len(), seed));
    let builder = JkBuilder::new(
        &basis,
        JkThresholds {
            coulomb: 0.0,
            exchange: 0.0,
        },
    );
    let both = builder.build(&[densities[0].as_ref(), densities[1].as_ref()], true);
    assert_eq!(both.len(), 2);
    for (density, (j, k)) in densities.iter().zip(&both) {
        let (one_j, one_k) = builder.build(&[density.as_ref()], true).remove(0);
        assert!(largest_difference(j, &one_j) <= 1e-13 * largest(&one_j));
        let (k, one_k) = (k.as_ref().unwrap(), one_k.unwrap());
        assert!(largest_difference(k, &one_k) <= 1e-13 * largest(&one_k));
    }
}

/// Largest element, or 1 if that is larger.
fn largest(matrix: &Mat<f64>) -> f64 {
    largest_difference(matrix, &Mat::zeros(matrix.nrows(), matrix.ncols())).max(1.0)
}

#[test]
fn thread_count_does_not_matter() {
    let basis = BasisSet::load("cc-pVTZ", &water(), None).unwrap();
    let density = random_symmetric(basis.len(), 5);
    let with = |threads| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads);
        pool.build().unwrap().install(|| build(&basis, &density))
    };
    let ((j1, k1), (j8, k8)) = (with(1), with(8));
    assert!(largest_difference(&j1, &j8) <= 1e-11);
    assert!(largest_difference(&k1, &k8) <= 1e-11);
}

#[test]
fn results_are_symmetric() {
    let basis = BasisSet::load("6-31G*", &water(), None).unwrap();
    let (j, k) = build(&basis, &random_symmetric(basis.len(), 6));
    assert_eq!(largest_difference(&j, &j.transpose().to_owned()), 0.0);
    assert_eq!(largest_difference(&k, &k.transpose().to_owned()), 0.0);
}

#[test]
fn zero_density() {
    let basis = BasisSet::load("6-31G*", &water(), None).unwrap();
    let zero = Mat::zeros(basis.len(), basis.len());
    let (j, k) = build(&basis, &zero);
    assert_eq!(largest_difference(&j, &zero), 0.0);
    assert_eq!(largest_difference(&k, &zero), 0.0);
}

#[test]
fn no_densities() {
    let basis = BasisSet::load("6-31G*", &water(), None).unwrap();
    assert!(
        JkBuilder::new(&basis, JkThresholds::default())
            .build(&[], true)
            .is_empty()
    );
}

#[test]
fn exchange_is_optional() {
    let basis = BasisSet::load("6-31G*", &water(), None).unwrap();
    let density = random_symmetric(basis.len(), 9);
    let builder = JkBuilder::new(&basis, JkThresholds::default());
    let (j, k) = builder.build(&[density.as_ref()], false).remove(0);
    assert!(k.is_none());
    assert!(largest_difference(&j, &build(&basis, &density).0) <= 1e-10);
}

#[test]
fn distant_molecules_are_screened() {
    // Ten waters in a row, 20 bohr apart, with a density that does not reach across.
    let atoms: Vec<_> = (0..10)
        .flat_map(|i| WATER.map(|(e, [x, y, z])| (e, [x, y, z + 20.0 * f64::from(i)])))
        .collect();
    let basis = BasisSet::load("6-31G*", &molecule(&atoms, 0, 1), None).unwrap();
    let size = basis.len() / 10;
    let mut density = random_symmetric(basis.len(), 8);
    for i in 0..basis.len() {
        for j in 0..basis.len() {
            if i / size != j / size {
                density[(i, j)] = 0.0;
            }
        }
    }
    let run = |thresholds| {
        let builder = JkBuilder::new(&basis, thresholds);
        let (j, k) = builder.build(&[density.as_ref()], true).remove(0);
        (
            j,
            k.unwrap(),
            builder.computed_quartets(),
            builder.all_quartets(),
        )
    };
    let (j, k, computed, all) = run(JkThresholds::default());
    let (exact_j, exact_k, _, _) = run(JkThresholds {
        coulomb: 0.0,
        exchange: 0.0,
    });
    assert!(largest_difference(&j, &exact_j) <= 1e-8);
    assert!(largest_difference(&k, &exact_k) <= 1e-8);
    let pairs = (basis.shells().len() * (basis.shells().len() + 1) / 2) as u64;
    assert_eq!(all, pairs * (pairs + 1) / 2);
    assert!(computed * 10 <= all, "{computed} of {all} quartets");
    assert!(computed > 0);
}

#[test]
fn every_density_block_is_screened_for() {
    // J and K of one density block at a time, so that no other block can make up for a forgotten
    // one, add up to those of the whole density.
    let basis = BasisSet::load("6-31G*", &water(), None).unwrap();
    let full = random_symmetric(basis.len(), 10);
    let shells = basis.shells();
    let end = |i: usize| shells.get(i + 1).map_or(basis.len(), |s| s.offset);
    let zero = || Mat::<f64>::zeros(basis.len(), basis.len());
    let (mut j_sum, mut k_sum) = (zero(), zero());
    for a in 0..shells.len() {
        for b in 0..=a {
            let (rows, columns) = (shells[a].offset..end(a), shells[b].offset..end(b));
            let inside = |i, j| rows.contains(&i) && columns.contains(&j);
            let block = Mat::from_fn(basis.len(), basis.len(), |i, j| {
                if inside(i, j) || inside(j, i) {
                    full[(i, j)]
                } else {
                    0.0
                }
            });
            let (j, k) = build(&basis, &block);
            j_sum += j;
            k_sum += k;
        }
    }
    let (j, k) = build(&basis, &full);
    assert!(largest_difference(&j_sum, &j) <= 1e-9);
    assert!(largest_difference(&k_sum, &k) <= 1e-9);
}

#[test]
#[should_panic(expected = "must match the basis set")]
fn density_of_the_wrong_size() {
    let basis = BasisSet::load("6-31G*", &water(), None).unwrap();
    build(&basis, &Mat::zeros(3, 3));
}
