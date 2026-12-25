//! Times restricted Hartree-Fock on α-tocopherol, and its gradient; `tools/reference/speed.sh`
//! compares them with PySCF. Run it from the `rust` folder; an argument sets both screening
//! thresholds.

use std::error::Error;
use std::time::Instant;

use meta_basis::{AngularKind, BasisSet};
use meta_scf::{JkBuilder, JkThresholds, Reference, ScfOptions, hf_gradient, run_hf};

const MOLECULE: &str = "../metastudio/benchmarks/molecules/alpha-tocopherol.sdf";

fn main() -> Result<(), Box<dyn Error>> {
    let mut options = ScfOptions::default();
    if let Some(threshold) = std::env::args().nth(1) {
        let threshold = threshold.parse()?;
        options.thresholds = JkThresholds {
            coulomb: threshold,
            exchange: threshold,
        };
    }
    let molecule = meta_mol::read_sdf(&std::fs::read_to_string(MOLECULE)?, 1)?;
    let basis = BasisSet::load("6-31G*", &molecule, Some(AngularKind::Cartesian))?;

    let start = Instant::now();
    let result = run_hf(&molecule, &basis, Reference::Restricted, &options, None)?;
    let scf = start.elapsed().as_secs_f64();
    eprintln!("SCF {scf:.1} s, {} iterations", result.iterations);

    let start = Instant::now();
    let gradient = hf_gradient(&molecule, &basis, &result)?;
    let gradient_seconds = start.elapsed().as_secs_f64();
    let squares = gradient.iter().flatten().map(|g| g * g);
    let norm = squares.sum::<f64>().sqrt();
    eprintln!("gradient {gradient_seconds:.1} s");

    // With the final density; that of separate atoms would leave out most of the work.
    let builder = JkBuilder::new(&basis, options.thresholds);
    let density = result.spins[0].density.as_ref();
    let mut builds = [0.0; 3];
    for seconds in &mut builds {
        let start = Instant::now();
        std::hint::black_box(builder.build(&[density], true));
        *seconds = start.elapsed().as_secs_f64();
        eprintln!("full build {seconds:.2} s");
    }
    builds.sort_by(f64::total_cmp);
    println!(
        "{{\"program\": \"metastudio\", \"functions\": {}, \"threads\": {}, \"simd\": \"{:?}\", \
         \"thresholds\": [{:e}, {:e}], \"computed_quartets\": {}, \"all_quartets\": {}, \
         \"full_build_median_seconds\": {:.2}, \"scf_seconds\": {scf:.1}, \
         \"gradient_seconds\": {gradient_seconds:.1}, \"gradient_norm\": {norm:.8}, \
         \"cycles\": {}, \"energy\": {:.8}}}",
        basis.len(),
        rayon::current_num_threads(),
        meta_ints::simd_level(),
        options.thresholds.coulomb,
        options.thresholds.exchange,
        builder.computed_quartets(),
        builder.all_quartets(),
        builds[1],
        result.iterations,
        result.energy,
    );
    Ok(())
}
