//! The `metastudio` command.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use meta_basis::AngularKind;
use meta_mol::{Need, read_file};
use meta_scf::{GridSpec, QmEngine, RunRecord, ScfOptions, Theory};

/// Debye in one atomic unit of dipole moment.
const DEBYE: f64 = 2.541746;

/// Hartree-Fock and density functional calculations.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Compute the energy of a molecule
    Energy(Options),
    /// Compute the energy and its derivative with respect to the positions of the atoms
    Gradient(Options),
}

#[derive(Args)]
struct Options {
    /// Molecule: an .xyz, .sdf or .mol file
    file: PathBuf,
    /// hf, svwn5, pbe, pbe0, b3lyp5 (as in GAMESS) or b3lyp-rpa (as in Gaussian)
    #[arg(long)]
    method: String,
    /// Basis set, such as "6-31G*" or cc-pvtz
    #[arg(long)]
    basis: String,
    /// Total charge [default: the file's, or 0]
    #[arg(long, allow_negative_numbers = true)]
    charge: Option<i32>,
    /// Number of unpaired electrons plus 1
    #[arg(long, default_value_t = 1)]
    multiplicity: u32,
    /// Use spherical d and f functions [default: the basis set's convention]
    #[arg(long, conflicts_with = "cartesian")]
    spherical: bool,
    /// Use Cartesian d and f functions [default: the basis set's convention]
    #[arg(long)]
    cartesian: bool,
    /// Use up to 99 radial by 590 angular points per atom instead of 75 by 302
    #[arg(long)]
    fine_grid: bool,
    /// Approximate the Coulomb energy; energies only
    #[arg(long)]
    density_fitting: bool,
    /// Most SCF iterations
    #[arg(long, default_value_t = ScfOptions::default().max_iter)]
    max_iter: usize,
    /// Threads to use [default: all]
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    threads: Option<u16>,
    /// Also write a full record of the calculation to this file
    #[arg(long)]
    json: Option<PathBuf>,
}

fn main() -> ExitCode {
    let (options, need) = match Cli::parse().command {
        Command::Energy(options) => (options, Need::Energy),
        Command::Gradient(options) => (options, Need::Gradient),
    };
    match run(&options, need) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: &Options, need: Need) -> Result<(), String> {
    let grid = if options.fine_grid {
        GridSpec::FINE
    } else {
        GridSpec::DEFAULT
    };
    let theory = Theory::parse(&options.method, grid).map_err(|e| e.to_string())?;
    let molecule = read_file(&options.file, options.charge, options.multiplicity)
        .map_err(|e| e.to_string())?;
    let engine = QmEngine {
        kind: match (options.cartesian, options.spherical) {
            (true, _) => Some(AngularKind::Cartesian),
            (_, true) => Some(AngularKind::Spherical),
            _ => None,
        },
        options: ScfOptions {
            max_iter: options.max_iter,
            density_fitting: options.density_fitting,
            ..ScfOptions::default()
        },
        ..QmEngine::new(theory, &options.basis)
    };
    if let Some(threads) = options.threads {
        rayon::ThreadPoolBuilder::new()
            .num_threads(usize::from(threads))
            .build_global()
            .map_err(|e| e.to_string())?;
    }
    let record = engine.run(&molecule, need).map_err(|e| e.to_string())?;
    show(&record);
    if let Some(path) = &options.json {
        let text = serde_json::to_string_pretty(&record).map_err(|e| e.to_string())?;
        std::fs::write(path, text + "\n")
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    Ok(())
}

fn show(record: &RunRecord) {
    for warning in &record.warnings {
        eprintln!("warning: {warning}");
    }
    let method = record.functional.as_deref().unwrap_or("Hartree-Fock");
    println!("Method      {method}, {}", record.reference);
    println!(
        "Basis set   {}, {} {} functions",
        record.basis, record.functions, record.kind
    );
    if let Some(grid) = &record.grid {
        let pruned = if grid.pruned { ", pruned" } else { "" };
        println!("Grid        ({},{}){pruned}", grid.radial, grid.angular);
    }
    println!(
        "SCF         converged in {} iterations, {:.1} s on {} threads in all",
        record.iterations, record.wall_seconds, record.threads
    );
    println!("Energy      {:.8} hartree", record.energy);
    if record.reference == "unrestricted" {
        println!("S²          {:.4}", record.s_squared);
    }
    let [x, y, z] = record.dipole.map(|d| d * DEBYE);
    let size = (x * x + y * y + z * z).sqrt();
    println!("Dipole      {size:.4} debye ({x:.4}, {y:.4}, {z:.4})");
    println!("\nAtom   Mulliken charge");
    for (i, (atom, charge)) in record.atoms.iter().zip(&record.charges).enumerate() {
        println!("{:4} {:2} {charge:10.5}", i + 1, atom.symbol);
    }
    if let Some(gradient) = &record.gradient {
        println!("\nAtom   Gradient in hartree/bohr: x, y, z");
        for (i, (atom, [x, y, z])) in record.atoms.iter().zip(gradient).enumerate() {
            println!("{:4} {:2} {x:13.8} {y:13.8} {z:13.8}", i + 1, atom.symbol);
        }
    }
}
