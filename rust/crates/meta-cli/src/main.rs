//! The `metastudio` command.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use meta_basis::AngularKind;
use meta_mol::{BOHR_IN_ANGSTROM, Molecule, Need, read_file, write_file};
use meta_mta::{FragmentLimits, FragmentSet, Fragmenter, SphereFragmenter, relative_cost};
use meta_opt::{Header, OptError, OptOptions, Progress, optimize_with_history};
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
    /// Find the geometry of lowest energy near the given one
    Optimize(OptimizeOptions),
    /// Divide a large molecule into overlapping fragments, for the molecular tailoring approach
    Fragment(FragmentOptions),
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

#[derive(Args)]
struct OptimizeOptions {
    #[command(flatten)]
    options: Options,
    /// Final geometry, an .xyz file [default: ethanol-opt.xyz for ethanol.sdf, beside it]
    #[arg(long)]
    out: Option<PathBuf>,
    /// Every step, to go on from later [default: ethanol-opt.jsonl for ethanol.sdf, beside it]
    #[arg(long)]
    history: Option<PathBuf>,
    /// Go on with the run in the history file
    #[arg(long)]
    resume: bool,
    /// Most energies computed, with those before --resume
    #[arg(long, default_value_t = OptOptions::default().max_steps)]
    max_steps: usize,
}

#[derive(Args)]
struct FragmentOptions {
    /// Molecule: an .xyz, .sdf or .mol file
    file: PathBuf,
    /// How far around every atom some fragment must reach, in ångström
    #[arg(long, default_value_t = 4.0, allow_negative_numbers = true)]
    goodness: f64,
    /// Most atoms in a fragment, without caps [default: the number expected to be fastest]
    #[arg(long)]
    max_atoms: Option<usize>,
    /// Total charge [default: the file's, or 0]
    #[arg(long, allow_negative_numbers = true)]
    charge: Option<i32>,
    /// Number of unpaired electrons plus 1
    #[arg(long, default_value_t = 1)]
    multiplicity: u32,
    /// Also write the fragments to this file, as JSON
    #[arg(long)]
    out: Option<PathBuf>,
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Energy(options) => run(&options, Need::Energy),
        Command::Gradient(options) => run(&options, Need::Gradient),
        Command::Optimize(options) => optimize(&options),
        Command::Fragment(options) => fragment(&options),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: &Options, need: Need) -> Result<(), String> {
    let (molecule, engine) = prepare(options)?;
    let record = engine.run(&molecule, need).map_err(|e| e.to_string())?;
    show(&record);
    save(&record, options)
}

/// Reads the molecule and the settings.
fn prepare(options: &Options) -> Result<(Molecule, QmEngine), String> {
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
    Ok((molecule, engine))
}

fn save(record: &RunRecord, options: &Options) -> Result<(), String> {
    if let Some(path) = &options.json {
        let text = serde_json::to_string_pretty(record).map_err(|e| e.to_string())?;
        std::fs::write(path, text + "\n")
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    Ok(())
}

fn optimize(o: &OptimizeOptions) -> Result<(), String> {
    let (molecule, engine) = prepare(&o.options)?;
    let beside = |ending: &str| {
        let stem = o.options.file.file_stem().unwrap_or_default();
        let name = format!("{}-opt.{ending}", stem.to_string_lossy());
        o.options.file.with_file_name(name)
    };
    let out = o.out.clone().unwrap_or_else(|| beside("xyz"));
    let history = o.history.clone().unwrap_or_else(|| beside("jsonl"));
    check_files(&out, &history, o.options.json.as_deref())?;
    if !o.resume && history.exists() {
        let history = history.display();
        return Err(format!(
            "{history} exists already; go on with that run with --resume, or choose another \
             name with --history"
        ));
    }

    let label = engine.label(&molecule).map_err(|e| e.to_string())?;
    let engine = engine.reusing_density();
    let header = Header::new(&molecule, &label);
    let options = OptOptions {
        max_steps: o.max_steps,
        ..OptOptions::default()
    };
    let mut first = true;
    let watch = &mut |progress: &Progress| {
        if first {
            println!("Step        Energy      change   gradient max/rms      step max/rms");
        }
        first = false;
        show_step(progress);
        ControlFlow::Continue(())
    };
    let run = optimize_with_history(
        &molecule, &engine, &header, &options, &history, o.resume, watch,
    );
    let result = run.map_err(|error| match error {
        OptError::NotConverged { .. } => {
            format!("{error}; to go on, use --resume with a larger --max-steps")
        }
        _ => error.to_string(),
    })?;
    let mut record = engine
        .record_at(&result.molecule)
        .map_err(|e| e.to_string())?;
    for warning in result.warnings {
        if !record.warnings.contains(&warning) {
            record.warnings.push(warning);
        }
    }

    // It may have appeared during the run.
    let written = refuse_existing(&out).and_then(|()| {
        let comment = format!(
            "energy {:.8} hartree, method {}, basis {}, charge {}, multiplicity {}",
            record.energy, record.method, record.basis, record.charge, record.multiplicity
        );
        write_file(&out, &result.molecule, &comment).map_err(|e| e.to_string())
    });
    println!("\nOptimized in {} steps", result.steps);
    if written.is_ok() {
        println!("Geometry    {}", out.display());
    }
    println!("History     {}\n", history.display());
    show(&record);
    save(&record, &o.options)?;
    written
}

fn fragment(o: &FragmentOptions) -> Result<(), String> {
    if let Some(out) = &o.out {
        refuse_existing(out)?;
    }
    let molecule = read_file(&o.file, o.charge, o.multiplicity)
        .and_then(Molecule::with_connectivity)
        .map_err(|e| e.to_string())?;
    let limits = FragmentLimits {
        goodness: o.goodness / BOHR_IN_ANGSTROM,
        most_atoms: o.max_atoms,
    };
    let fragments = SphereFragmenter
        .fragment(&molecule, &limits)
        .map_err(|e| e.to_string())?;
    if let Some(out) = &o.out {
        std::fs::write(out, fragments.to_json(&molecule))
            .map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    }
    show_fragments(&molecule, &fragments);
    Ok(())
}

/// Finds what would go wrong with the files only at the end of a long run.
fn check_files(out: &Path, history: &Path, json: Option<&Path>) -> Result<(), String> {
    let ending = out.extension().unwrap_or_default();
    if !ending.eq_ignore_ascii_case("xyz") {
        return Err(format!("{} must end in .xyz", out.display()));
    }
    let files = [Some(out), Some(history), json];
    let files: Vec<&Path> = files.into_iter().flatten().collect();
    for (i, file) in files.iter().enumerate() {
        if files[..i].contains(file) {
            return Err(format!("{} cannot be used for two files", file.display()));
        }
        let folder = file.parent().filter(|f| !f.as_os_str().is_empty());
        if let Some(folder) = folder.filter(|f| !f.is_dir()) {
            return Err(format!("there is no folder {}", folder.display()));
        }
    }
    refuse_existing(out)
}

fn refuse_existing(out: &Path) -> Result<(), String> {
    if out.exists() {
        let out = out.display();
        return Err(format!(
            "{out} exists already; move it, or choose another name with --out"
        ));
    }
    Ok(())
}

fn show_fragments(m: &Molecule, fragments: &FragmentSet) {
    let cost = relative_cost(m, fragments);
    if cost > 1.0 {
        eprintln!(
            "warning: these fragments are expected to take longer than the whole molecule; ask \
             for a lower R-goodness, or compute it without fragments"
        );
    }
    let mains = fragments.mains();
    let goodness = fragments.goodness(m);
    if goodness.lowest.is_finite() {
        let sizes = mains.iter().map(|f| f.len());
        let (least, most) = (sizes.clone().min(), sizes.max());
        println!(
            "Fragments   {}, of {} to {} atoms",
            mains.len(),
            least.unwrap_or(0),
            most.unwrap_or(0)
        );
    } else {
        println!("Fragments   1, the whole molecule");
    }
    println!("Terms       {}", fragments.terms().len());
    if goodness.lowest.is_finite() {
        let atom = goodness.each.iter().position(|&r| r == goodness.lowest);
        println!(
            "R-goodness  {:.2} Å at atom {}; {:.2} Å without pendant atoms",
            goodness.lowest * BOHR_IN_ANGSTROM,
            atom.unwrap_or(0) + 1,
            goodness.lowest_without_pendant * BOHR_IN_ANGSTROM
        );
    } else {
        println!("R-goodness  unlimited");
    }
    println!("Cost        about {cost:.2} of the whole molecule");
    println!("\nTerm  Sign  Atoms  Caps");
    for (k, (term, caps)) in fragments.terms().iter().zip(fragments.caps()).enumerate() {
        let part = if mains.contains(&term.atoms) {
            "fragment"
        } else {
            "overlap"
        };
        println!(
            "{:4} {:+5} {:6} {:5}  {part}",
            k + 1,
            term.coefficient,
            term.atoms.len(),
            caps.len()
        );
    }
}

fn show_step(p: &Progress) {
    let change = p.change.map_or(String::new(), |c| format!("{c:.2e}"));
    println!(
        "{:4} {:15.8} {change:>10}   {:9.2e} {:9.2e}  {:9.2e} {:9.2e}",
        p.number, p.step.energy, p.max_gradient, p.rms_gradient, p.max_step, p.rms_step
    );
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
