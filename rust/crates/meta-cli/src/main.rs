//! The `metastudio` command.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use meta_basis::AngularKind;
use meta_mol::{BOHR_IN_ANGSTROM, EnergyModel, Molecule, Need, read_file, write_file};
use meta_mta::{
    FragmentLimits, FragmentSet, Fragmenter, MakeModel, MtaModel, MtaOptions, MtaRecord,
    SphereFragmenter, TermDone, VibrationRecord, hessian, not_optimized, relative_cost,
    vibration_record,
};
use meta_opt::{Header, History, OptError, OptOptions, Optimized, Progress, optimize_with_history};
use meta_scf::{GridSpec, QmEngine, RunRecord, ScfOptions, Theory};
use serde::Serialize;

/// Debye in one atomic unit of dipole moment.
const DEBYE: f64 = 2.541746;
/// Kilojoules per mole in one hartree.
const KILOJOULE: f64 = 2625.4996;
/// The R-goodness that `--mta` asks for by itself, in ångström.
const DEFAULT_GOODNESS: f64 = 4.0;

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
    Energy(RunOptions),
    /// Compute the energy and its derivative with respect to the positions of the atoms
    Gradient(RunOptions),
    /// Find the geometry of lowest energy near the given one
    Optimize(OptimizeOptions),
    /// Find the vibrations of an optimized molecule and its zero-point energy
    Frequencies(RunOptions),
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
struct RunOptions {
    #[command(flatten)]
    options: Options,
    #[command(flatten)]
    tailoring: TailoringOptions,
}

#[derive(Args)]
#[command(next_help_heading = "Molecular tailoring approach (MTA), for large molecules")]
struct TailoringOptions {
    /// Compute overlapping fragments that reach this far around every atom, in ångström
    /// [default: 4]
    #[arg(long, value_name = "Å", num_args = 0..=1, allow_negative_numbers = true)]
    mta: Option<Option<f64>>,
    /// Most atoms in a fragment, without caps [default: the number expected to be fastest]
    #[arg(long, requires = "mta")]
    max_atoms: Option<usize>,
    /// Use the fragments in this file, made by `metastudio fragment`
    #[arg(long, requires = "mta", conflicts_with = "max_atoms")]
    fragments: Option<PathBuf>,
    /// Fragments computed at the same time; they share the threads
    #[arg(long, requires = "mta", default_value_t = 1)]
    workers: usize,
    /// Leave the caps out of the gradient, as published in 2006; not exactly the derivative
    #[arg(long, requires = "mta")]
    published_gradient: bool,
    /// Atoms with the unpaired electrons, counted from 1, such as 3,4
    #[arg(long, requires = "mta", value_delimiter = ',',
          value_parser = clap::value_parser!(u32).range(1..))]
    radical_atoms: Vec<u32>,
}

#[derive(Args)]
struct OptimizeOptions {
    #[command(flatten)]
    options: Options,
    #[command(flatten)]
    tailoring: TailoringOptions,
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
    #[arg(long, default_value_t = DEFAULT_GOODNESS, allow_negative_numbers = true)]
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
        Command::Frequencies(options) => vibrations(&options),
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

fn run(o: &RunOptions, need: Need) -> Result<(), String> {
    let options = &o.options;
    let (molecule, engine) = prepare(options)?;
    if let Some(goodness) = o.tailoring.mta {
        return tailor(options, &o.tailoring, goodness, molecule, engine, need);
    }
    let record = engine.run(&molecule, need).map_err(|e| e.to_string())?;
    show(&record);
    save(&record, options)
}

/// Computes the molecule from its fragments.
fn tailor(
    options: &Options,
    t: &TailoringOptions,
    goodness: Option<f64>,
    molecule: Molecule,
    engine: QmEngine,
    need: Need,
) -> Result<(), String> {
    let title = title(&engine);
    let (molecule, model) = tailored(t, goodness, molecule, engine, need)?;
    let model = model.watched_by(Box::new(|news| {
        show_term(news);
        ControlFlow::Continue(())
    }));
    let record = model.run(&molecule, need).map_err(|e| e.to_string())?;
    println!();
    show_tailored(&record, &title);
    save(&record, options)
}

/// Computes the vibrations, whole or from fragments.
fn vibrations(o: &RunOptions) -> Result<(), String> {
    let options = &o.options;
    let (molecule, engine) = prepare(options)?;
    let engine = engine.for_second_derivatives();
    let watch = &mut |done: usize, of: usize| {
        show_progress(done, of);
        ControlFlow::Continue(())
    };
    let Some(goodness) = o.tailoring.mta else {
        let engine = engine.reusing_density();
        let record = engine.record_at(&molecule).map_err(|e| e.to_string())?;
        show(&record);
        let gradient = record.gradient.clone().unwrap_or_default();
        warn_early(&gradient);
        let found = hessian(&molecule, &engine, watch).map_err(|e| e.to_string())?;
        let known = record.warnings.clone();
        let record =
            vibration_record(&molecule, record, &gradient, found).map_err(|e| e.to_string())?;
        show_vibrations(&record, &known);
        return save(&record, options);
    };
    let title = title(&engine);
    let (molecule, model) = tailored(&o.tailoring, goodness, molecule, engine, Need::Gradient)?;
    let record = model.record_at(&molecule).map_err(|e| e.to_string())?;
    show_tailored(&record, &title);
    let gradient = record.gradient.clone().unwrap_or_default();
    warn_early(&gradient);
    let found = model.hessian(&molecule, watch).map_err(|e| e.to_string())?;
    let known = record.warnings.clone();
    let record =
        vibration_record(&molecule, record, &gradient, found).map_err(|e| e.to_string())?;
    show_vibrations(&record, &known);
    save(&record, options)
}

/// Says that the geometry is not optimized before the long part.
fn warn_early(gradient: &[[f64; 3]]) {
    if let Some(warning) = not_optimized(gradient) {
        eprintln!("warning: {warning}");
    }
    println!();
}

fn title(engine: &QmEngine) -> String {
    format!("{}, {}", engine.theory.name(), engine.basis)
}

/// The model of a molecule made of fragments, and the molecule with its bonds.
fn tailored(
    t: &TailoringOptions,
    goodness: Option<f64>,
    molecule: Molecule,
    engine: QmEngine,
    need: Need,
) -> Result<(Molecule, MtaModel), String> {
    let options = &engine.options;
    if options.density_fitting && need == Need::Gradient {
        return Err("there are no gradients with density fitting; turn it off".to_string());
    }
    let molecule = molecule.with_connectivity().map_err(|e| e.to_string())?;
    let mta = MtaOptions {
        workers: t.workers,
        published_gradient: t.published_gradient,
        radical_atoms: t.radical_atoms.iter().map(|&a| a as usize - 1).collect(),
        model: engine.label(&molecule).map_err(|e| e.to_string())?,
    };
    let make: MakeModel = Box::new(move |careful| {
        let engine = engine.clone();
        if careful {
            Box::new(engine.careful())
        } else {
            Box::new(engine.reusing_density())
        }
    });
    let model = match &t.fragments {
        Some(_) if goodness.is_some() => {
            return Err(
                "the file decides about the fragments; leave out the distance after --mta"
                    .to_string(),
            );
        }
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            let set = FragmentSet::from_json(&text, &molecule).map_err(|e| e.to_string())?;
            MtaModel::with_fragments(set, mta, make)
        }
        None => {
            let limits = FragmentLimits {
                goodness: goodness.unwrap_or(DEFAULT_GOODNESS) / BOHR_IN_ANGSTROM,
                most_atoms: t.max_atoms,
            };
            MtaModel::new(Box::new(SphereFragmenter), limits, mta, make)
        }
    };
    Ok((molecule, model))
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

fn save(record: &impl Serialize, options: &Options) -> Result<(), String> {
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

    let files = Files { out, history };
    if let Some(goodness) = o.tailoring.mta {
        return optimize_tailored(o, goodness, molecule, engine, &files);
    }
    let label = engine.label(&molecule).map_err(|e| e.to_string())?;
    let engine = engine.reusing_density();
    let result = search(o, &molecule, &engine, &label, &files, &mut |_| ())?;
    let mut record = engine
        .record_at(&result.molecule)
        .map_err(|e| e.to_string())?;
    add_warnings(&mut record.warnings, &result.warnings);
    let level = format!("method {}, basis {}", record.method, record.basis);
    let written = finish(&result, record.energy, &level, &files);
    show(&record);
    save(&record, &o.options)?;
    written
}

/// Where an optimization writes.
struct Files {
    out: PathBuf,
    history: PathBuf,
}

/// Optimizes with the energy and gradient from fragments.
fn optimize_tailored(
    o: &OptimizeOptions,
    goodness: Option<f64>,
    molecule: Molecule,
    engine: QmEngine,
    files: &Files,
) -> Result<(), String> {
    let title = title(&engine);
    let level = format!(
        "MTA, method {}, basis {}",
        engine.theory.name(),
        engine.basis
    );
    let (molecule, model) = tailored(&o.tailoring, goodness, molecule, engine, Need::Gradient)?;
    let label = model.label();
    if o.resume {
        // The same fragments as in the earlier run, which depend on the way it took.
        let header = Header::new(&molecule, &label);
        let (_, steps) = History::resume(&files.history, &header).map_err(|e| e.to_string())?;
        let earlier: Vec<_> = steps.into_iter().map(|step| step.positions).collect();
        model
            .follow(&molecule, &earlier)
            .map_err(|e| e.to_string())?;
    }
    let mut surface = model.fragments().map(|set| set.id());
    let before_step = &mut |progress: &Progress| {
        let now = progress.step.surface;
        if surface.replace(now).is_some_and(|before| before != now) {
            let count = model.fragments().map_or(0, |set| set.mains().len());
            println!("     New fragments, now {count}; the energy starts a new comparison");
        }
    };
    let result = search(o, &molecule, &model, &label, files, before_step)?;
    let mut record = model
        .record_at(&result.molecule)
        .map_err(|e| e.to_string())?;
    add_warnings(&mut record.warnings, &result.warnings);
    let written = finish(&result, record.energy, &level, files);
    show_tailored(&record, &title);
    save(&record, &o.options)?;
    written
}

/// Runs an optimization and shows its steps.
fn search(
    o: &OptimizeOptions,
    molecule: &Molecule,
    model: &dyn EnergyModel,
    label: &str,
    files: &Files,
    before_step: &mut dyn FnMut(&Progress),
) -> Result<Optimized, String> {
    let header = Header::new(molecule, label);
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
        before_step(progress);
        show_step(progress);
        ControlFlow::Continue(())
    };
    let history = &files.history;
    let run = optimize_with_history(molecule, model, &header, &options, history, o.resume, watch);
    run.map_err(|error| match error {
        OptError::NotConverged { .. } => {
            format!("{error}; to go on, use --resume with a larger --max-steps")
        }
        _ => error.to_string(),
    })
}

fn add_warnings(warnings: &mut Vec<String>, more: &[String]) {
    for warning in more {
        if !warnings.contains(warning) {
            warnings.push(warning.clone());
        }
    }
}

/// Writes the final geometry and shows where everything is.
fn finish(result: &Optimized, energy: f64, level: &str, files: &Files) -> Result<(), String> {
    let m = &result.molecule;
    // It may have appeared during the run.
    let written = refuse_existing(&files.out).and_then(|()| {
        let comment = format!(
            "energy {energy:.8} hartree, {level}, charge {}, multiplicity {}",
            m.charge(),
            m.multiplicity()
        );
        write_file(&files.out, m, &comment).map_err(|e| e.to_string())
    });
    println!("\nOptimized in {} steps", result.steps);
    if written.is_ok() {
        println!("Geometry    {}", files.out.display());
    }
    println!("History     {}\n", files.history.display());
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

fn show_term(news: &TermDone) {
    if news.done == 1 {
        println!("Done     Term  Atoms  Caps     Seconds");
    }
    let progress = format!("{}/{}", news.done, news.of);
    println!(
        "{progress:7} {:5} {:6} {:5} {:11.1}",
        news.number,
        news.term.atoms.len(),
        news.term.caps.len(),
        news.term.seconds
    );
}

fn show_tailored(record: &MtaRecord, title: &str) {
    for warning in &record.warnings {
        eprintln!("warning: {warning}");
    }
    println!("MTA         {title}");
    let sizes = record.fragments.iter().map(Vec::len);
    match record.goodness_angstrom {
        Some(goodness) => {
            let (least, most) = (sizes.clone().min(), sizes.max());
            println!(
                "Fragments   {}, of {} to {} atoms",
                record.fragments.len(),
                least.unwrap_or(0),
                most.unwrap_or(0)
            );
            println!("Terms       {}", record.terms.len());
            println!("R-goodness  {goodness:.2} Å");
        }
        None => println!("Fragments   1, the whole molecule"),
    }
    println!(
        "Apart       {:.1}% of the pairs of atoms are in no term together",
        100.0 * record.pairs_apart
    );
    if record.charge_corrections > 0 {
        println!(
            "Charges     {} pairs of charged groups corrected",
            record.charge_corrections
        );
    }
    let repeated = record.terms.iter().filter(|term| term.repeated).count();
    if repeated > 0 {
        println!("Repeated    {repeated} terms, with more SCF iterations");
    }
    println!(
        "Time        {:.1} s on {} threads in all; estimated {:.2} of the whole molecule",
        record.wall_seconds, record.threads, record.relative_cost
    );
    println!("Energy      {:.8} hartree", record.energy);
    if let Some(gradient) = &record.gradient {
        show_gradient(record.atoms.iter().map(|a| a.symbol.as_str()), gradient);
    }
}

fn show_gradient<'a>(symbols: impl Iterator<Item = &'a str>, gradient: &[[f64; 3]]) {
    println!("\nAtom   Gradient in hartree/bohr: x, y, z");
    for (i, (symbol, [x, y, z])) in symbols.zip(gradient).enumerate() {
        println!("{:4} {symbol:2} {x:13.8} {y:13.8} {z:13.8}", i + 1);
    }
}

/// Shows about ten lines in all.
fn show_progress(done: usize, of: usize) {
    // Always two more than before.
    let tenth = |done: usize| 10 * done / of;
    if tenth(done) > tenth(done - 2) {
        println!("{done}/{of} gradients");
    }
}

/// Leaves out the warnings that are known, or were given before the second derivatives.
fn show_vibrations<R>(record: &VibrationRecord<R>, known: &[String]) {
    for warning in &record.warnings {
        if !known.contains(warning) && !warning.starts_with("the geometry is not optimized") {
            eprintln!("warning: {warning}");
        }
    }
    println!("\nMode   Wavenumber in cm⁻¹");
    for (i, wavenumber) in record.wavenumbers.iter().enumerate() {
        println!("{:4} {wavenumber:12.2}", i + 1);
    }
    let energy = record.zero_point_energy;
    println!(
        "\nZero point  {energy:.8} hartree, {:.2} kJ/mol",
        energy * KILOJOULE
    );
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
        show_gradient(record.atoms.iter().map(|a| a.symbol.as_str()), gradient);
    }
}
