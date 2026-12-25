//! Two-electron integrals per second, with and without special instructions:
//! `cargo bench -p meta-ints`.

use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use meta_basis::{AngularKind, BasisSet, Shell, n_sph};
use meta_ints::{EriEngine, ShellPairs, SimdLevel, simd_level};

/// Shells on eight centers, about as far apart as atoms in a molecule.
fn shells(l: u8, exponent: f64, primitives: i32) -> Vec<Shell> {
    (0..8)
        .map(|i| Shell {
            atom: i,
            l,
            center: [0, 1, 2].map(|k| 2.5 * (i >> k & 1) as f64 + 0.1 * i as f64),
            exps: (0..primitives)
                .map(|n| (exponent + 0.05 * i as f64) * 3_f64.powi(n))
                .collect(),
            coefs: vec![1.0; primitives as usize],
            offset: 0,
        })
        .collect()
}

fn eri(c: &mut Criterion) {
    let classes = [
        ("ssss", 0, 0),
        ("psps", 1, 0),
        ("pppp", 1, 1),
        ("dpdp", 2, 1),
        ("dddd", 2, 2),
        ("fpfp", 3, 1),
    ];
    // One primitive shows the cost of a shell quartet, three the cost of a primitive quartet.
    for ((name, la, lb), primitives) in classes.into_iter().flat_map(|c| [(c, 1), (c, 3)]) {
        let mut all = shells(la, 0.8, primitives);
        all.extend(shells(lb, 0.5, primitives));
        let basis = BasisSet::from_shells(all, AngularKind::Spherical);
        let pairs = ShellPairs::new(&basis, 1e-14);
        // Pairs of a shell from the first list and one from the second.
        let chosen: Vec<u32> = (0..pairs.len() as u32)
            .filter(|&i| {
                let (a, b) = pairs.pair(i as usize);
                (a < 8) != (b < 8)
            })
            .take(32)
            .collect();
        let quartets: Vec<(u32, u32)> = chosen
            .iter()
            .flat_map(|&ab| chosen.iter().map(move |&cd| (ab, cd)))
            .collect();
        let block = (n_sph(la) * n_sph(lb)).pow(2);

        let mut group = c.benchmark_group(format!("{name}/{primitives}"));
        group.throughput(Throughput::Elements((quartets.len() * block) as u64));
        group.sample_size(15);
        group.warm_up_time(Duration::from_millis(300));
        group.measurement_time(Duration::from_millis(700));
        let mut levels = vec![SimdLevel::Portable, simd_level()];
        levels.dedup();
        for level in levels {
            let mut engine = EriEngine::new(&basis).with_simd_level(level);
            group.bench_function(format!("{level:?}"), |b| {
                b.iter(|| {
                    engine.batch(&pairs, &quartets, &mut |_, block| {
                        black_box(block);
                    });
                });
            });
        }
    }
}

criterion_group!(benches, eri);
criterion_main!(benches);
