# Desktop Application Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A window in which one can open or build a molecule, fragment it, correct the fragments, compute it and see the result.

**Architecture:** `meta-view` draws molecules with `wgpu` and knows no controls. `meta-app` holds a `Session`, which is a workspace folder plus what is selected, picked, hidden and turned. Everything the user does is a `Command` given to the session, so that buttons, Find and scripts share one path and most tests need no window. Calculations run in separate engine processes that write to folders (`meta-jobs`).

**Tech Stack:** Rust 1.98 (edition 2024); `eframe`/`egui`/`egui_kittest` 0.38.1, `wgpu` 30.0.2, all four fixed with `=`; `glam` 0.34, `bytemuck` 1.25, `rfd` 0.18 for file dialogs, `image` 0.25 for pictures, `tempfile` 3.27 in tests; serde/serde_json 1, thiserror 2.

**Spec:** `metastudio/docs/superpowers/specs/2027-01-01-desktop-application-design.md`

Paths are relative to the git root. Items marked **(my call)** are Claude's choices.

## How far this plan goes

The design has twelve pull requests. **The first three are planned here step by step.** Together they are a program that is useful alone: it opens molecules and proteins, finds, measures and selects.

**Pull requests 4 to 12 are fixed here in outline**: what each adds, the interfaces others rely on, and the tests that decide whether it is done. The steps of each are added to this file as the first commit of its own branch, so that they rest on code that exists and not on guesses. The author sees them in that pull request, or before any code if wanted. **(my call)**

## Global Constraints

- **PRs only.** Nothing is pushed to `master`. Each milestone is one branch and one pull request. The author approves; nobody merges or enables auto-merge without the author's word.
- **The Java code is permanent.** Never remove, move or edit it. All Rust goes in `rust/`.
- **No paper PDFs in the repository.** Cite by DOI.
- `meta-view` depends on `meta-mol` and the graphics crates only. `meta-app` uses `meta-mol`, `meta-mta`, `meta-jobs` and `meta-view`, never the integral or SCF crates.
- **Everything the user can do is a `Command`.** No button changes the session in any other way.
- Work that can take longer than a frame runs on another thread. An answer that arrives after the user has moved on is dropped.
- Inside the libraries: bohr, hartree, atoms from 0. `meta-view` uses Å in `f32`. The user sees Å, hartree, and atoms from 1, written with the symbol, as H82.
- An estimate is always labelled as one. A number never stands beside a geometry, method or scheme it does not belong to.
- Every error says what happened and what to do, and stays until it is dismissed. Library code does not panic on user input.
- Files of the workspace are written under a temporary name and renamed.
- The everyday test suite stays at about a minute; each pull request may add 5 s. Longer tests are `#[ignore]`.
- Run commands from `rust/`. Commit messages and PR descriptions carry no AI attribution lines.

## Review Focus

Most likely first. Each has a test in the task named.

1. **A protein from X-ray diffraction**, which has no hydrogens: it is shown and can be measured, the window says how many are missing, and the command line refuses to compute it. (Tasks 8 and 9)
2. **A file that can be looked at but not computed**, such as an XYZ file of an ion or radical: it opens, and the message says what is unclear. (Tasks 1 and 4)
3. **The disk is full, or the workspace folder has been moved away while the window is open**: the error stays on the screen, the file on disk stays whole, and the next change tries again. (Task 3)
4. **A computer without usable graphics**, such as some remote desktops: a message that names the reason, and no crash. (Tasks 2 and 5)
5. **File names with spaces and non-Latin letters, and two different files of the same name**: both open, and neither replaces the other. (Task 3)

## What was found while planning

The trial of the design showed that drawing is fast enough. It had copied a molecule in memory, so it did not show what follows. Both were measured with the present command line.

| Finding | Consequence |
|---|---|
| **Reading 50,059 atoms takes 10.3 s** on the author's laptop, with the bonds found from distances. 2,260 atoms take 0.17 s. Every pair of atoms is compared, when checking for atoms on top of each other and when finding bonds | Task 1 compares only neighbours |
| **1PRB cannot be fragmented today**, as the design expected, but for another reason. In the file, the hydrogen of Leu7 is 0.68 Å from the oxygen of Trp5. The distances then give a bond from that oxygen to the nitrogen, and a false charge of +1 | Bonds within and between residues come from the table alone, never from distances (Task 8) |
| Its right charge is 0: 8 Lys and the first residue are positive, 5 Glu, 3 Asp and the last residue negative, and His52 is neutral | The expected values of Task 8 |
| 0.68 Å between atoms that are not bonded is wrong in the file itself | The window names such contacts (Task 8). Energies of this geometry would mean little before an optimization |

## Where this departs from the design (my calls, please check)

| Design | Here | Why |
|---|---|---|
| Undo exists from pull request 3 | `Command` exists from pull request 1, undo from 3 | Adding commands later would mean writing the window twice |
| V3000 is read, SDF completed | In pull request 5, with the first molecule that the window itself saves | Nothing before writes one. Until then such a file is refused with the present message |
| PDB files are written | In pull request 2 | Belongs to the reader |
| `prop`, `subvol`, `interp` are Find words | Understood from pull request 3, answered from 8 on | They need grid values. Until then the answer says that there is no surface |
| Pictures are skipped where there is no graphics | On the automatic checks for Linux they must run, with a software renderer | Otherwise they could be skipped everywhere without anyone noticing |
| Starting with a charge that is unclear | The molecule opens, with a mark, and the charge can be typed | See Review Focus 2 |

## Milestones

| PR | Branch | Tasks | What the author can check |
|---|---|---|---|
| 0 | `desktop/plan` | none | This plan |
| 1 | `desktop/window` | 1–6 | Open the benchmark molecules, turn, zoom and pick; close and open the workspace |
| 2 | `desktop/pdb` | 7–9 | 1PRB with residues and charges; `metastudio fragment 1prb.pdb` |
| 3 | `desktop/find` | 10–12 | Find as in 2008, measurements, four views, undo |
| 4–12 | as listed below | outline | as in section 8 of the design |

Each starts when the one before is merged and the author says so.

## File structure

| File | Responsibility |
|---|---|
| `rust/crates/meta-mol/src/near.rs` | Pairs of atoms within a distance |
| `rust/crates/meta-mol/src/residues.rs` | Residues and chains; the table of amino acids |
| `rust/crates/meta-mol/src/io/pdb.rs` | Reading and writing PDB |
| `rust/crates/meta-view/src/scene.rs` | What is drawn: spheres and sticks in Å |
| `rust/crates/meta-view/src/camera.rs` | Turning, zoom, projection, picking |
| `rust/crates/meta-view/src/draw.rs`, `scene.wgsl` | Drawing with `wgpu`, into a texture or a picture |
| `rust/crates/meta-app/src/workspace.rs` | The folder: reading, writing, locking, rebuilding |
| `rust/crates/meta-app/src/session.rs` | The state and `Command`; `undo.rs` from Task 11 |
| `rust/crates/meta-app/src/find/` | The Find language: `parse.rs`, `run.rs` |
| `rust/crates/meta-app/src/measure.rs` | Distances, angles, dihedral angles |
| `rust/crates/meta-app/src/window/` | One file per part: `mod.rs`, `tree.rs`, `view.rs`, `details.rs`, `messages.rs`, `theme.rs` |
| `rust/crates/meta-app/src/main.rs` | The program `metastudio-desktop` **(my call)** |

---

## Pull request 1: window, workspace, 3D view, picking

### Task 1: Large molecules, and molecules with unclear charges

**Files:**
- Create: `rust/crates/meta-mol/src/near.rs`
- Modify: `rust/crates/meta-mol/src/{lib,bonds,molecule}.rs`
- Test: `rust/crates/meta-mol/tests/{bonds,molecule}.rs`

**Interfaces:**
- Consumes: `Molecule::with_connectivity(self) -> Result<Self, MolError>`, `MolError::UnclearCharges`
- Produces:
  - `pub(crate) fn near_pairs(points: &[[f64; 3]], within: f64) -> Vec<(usize, usize)>`, sorted, `i < j`, distance `<= within`
  - `pub fn Molecule::with_likely_connectivity(self) -> (Self, Option<MolError>)`: bonds always, charges too if they add up, otherwise the reason

- [x] **Step 1: Write the failing tests**
  - `near_pairs_agree_with_comparing_all`: 400 points from a fixed seed in a box of 20 bohr, at 1, 3 and 30 bohr, also with negative coordinates; equal to the plain double loop.
  - `one_far_atom_costs_nothing`: two atoms 1e9 bohr apart return no pair and use no large memory (cells in a map, not in an array).
  - `fifty_thousand_atoms_within_a_second`: 443 copies of taxol, 25 Å apart, through `read_xyz` and `with_connectivity`; the bonds are 443 times those of one copy. The time is asserted at 5 s, so that a busy test computer does not fail it, and printed.
  - `unclear_charges_keep_the_bonds`: guanidinium as XYZ with charge 1 gives all 9 bonds and `Some(UnclearCharges { found: 0, expected: 1 })`.

- [x] **Step 2: Run them and see them fail**

Run: `cargo test --release -p meta-mol`
Expected: `near_pairs` and `with_likely_connectivity` are not found.

- [x] **Step 3: Implement** with a map from cell to atoms, cell edge `within`. Use it in `check_positions` and `find_bonds`, whose search distance is the largest sum of radii in the molecule times 1.3. `check_positions` must report the same pair as today, the first in order. `with_connectivity` becomes a call of `with_likely_connectivity`.

- [x] **Step 4: Run the tests of the crate and of `meta-mta`**

Run: `cargo test --release -p meta-mol -p meta-mta`
Expected: PASS, with no expected value changed.

- [x] **Step 5: Measure**

Run: `target/release/metastudio fragment big50059.xyz --goodness 4 --charge 2`, the file made as in the third test
Expected: the same message about charges as before, within 1 s instead of 10.3 s. Record the time below.

- [x] **Step 6: Commit** `compare only neighbouring atoms when reading molecules`

### Task 2: Drawing and picking without a window

**Files:**
- Create: `rust/crates/meta-view/{Cargo.toml,src/lib.rs,src/scene.rs,src/camera.rs,src/draw.rs,src/scene.wgsl}`
- Modify: `rust/Cargo.toml`
- Test: `rust/crates/meta-view/tests/{camera,picture}.rs`, `tests/pictures/*.png`

**Interfaces:**
- Consumes: `Molecule`, `Bond`, `BondOrder`
- Produces:

```rust
pub struct Ball { pub centre: Vec3, pub radius: f32, pub colour: [f32; 3], pub outlined: bool }
pub struct Stick { pub from: Vec3, pub to: Vec3, pub radius: f32, pub colours: [[f32; 3]; 2] }
pub struct Scene { pub balls: Vec<Ball>, pub sticks: Vec<Stick>, /* ball -> atom */ }
pub struct Look<'a> { pub visible: &'a [bool], pub picked: &'a [bool] }
impl Scene { pub fn new(m: &Molecule, look: &Look) -> Self; pub fn atom_of(&self, ball: usize) -> usize; }

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Camera { pub turn: Quat, pub centre: Vec3, pub half_height: f32 }   // Å
impl Camera {
    pub fn fitting(scene: &Scene, aspect: f32) -> Self;
    pub fn dragged(self, pixels: Vec2, size: Vec2) -> Self;   // turns
    pub fn moved(self, pixels: Vec2, size: Vec2) -> Self;     // shifts
    pub fn zoomed(self, factor: f32, at: Vec2, size: Vec2) -> Self;
    pub fn project(&self, p: Vec3, size: Vec2) -> Vec3;       // pixels, and depth in Å
    pub fn atom_at(&self, scene: &Scene, pixel: Vec2, size: Vec2) -> Option<usize>;
    pub fn atoms_in(&self, scene: &Scene, a: Vec2, b: Vec2, size: Vec2) -> Vec<usize>;
}

pub struct Renderer;
impl Renderer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self;
    pub fn set_scene(&mut self, scene: &Scene);
    pub fn draw(&mut self, view: usize, camera: &Camera, size: [u32; 2], background: [f32; 3]) -> &wgpu::TextureView;
}
pub fn picture(scene: &Scene, camera: &Camera, size: [u32; 2], background: Option<[f32; 3]>) -> Result<RgbaImage, ViewError>;
pub enum ViewError { NoGraphics(String), TooLarge { size: [u32; 2], most: u32 } }
```

- [x] **Step 1: Write the failing tests of the camera**, with taxol
  - `projected_atoms_are_picked`: for every atom, `atom_at` its projected centre gives that atom or one in front of it, from 20 directions.
  - `hidden_atoms_are_not_picked`; `empty_space_gives_nothing`.
  - `zoom_keeps_the_point_under_the_mouse`, within 0.01 pixel.
  - `box_picks_centres_inside`, with the corners given in any order.
  - `one_atom_fits`: a single helium atom has a finite, non-zero `half_height`.
- [x] **Step 2: Run** `cargo test --release -p meta-view --test camera`. Expected: FAIL, nothing is defined.
- [x] **Step 3: Implement `scene.rs` and `camera.rs`.** Parallel projection, as in the trial. Radii: ball 0.36 Å, hydrogen 0.23 Å, stick 0.13 Å. A double bond is two sticks of 0.07 Å and a triple bond three, in the plane of the neighbours; an aromatic bond is one full and one dashed stick. Hydrogen light grey, carbon grey, nitrogen blue, oxygen red, sulfur yellow, others from a fixed table.
- [x] **Step 4: Run** the same. Expected: PASS.
- [x] **Step 5: Write the failing tests of pictures**
  - `taxol_looks_as_stored`, `bond_orders_look_as_stored` (benzene, ethene, ethyne), `picked_atoms_are_outlined`, `white_background`, `no_background` (empty pixels are see-through): 320 × 240, compared with the stored picture; fails if more than 1% of the pixels differ by more than 24 of 255 in any channel. A failing test writes the new picture to `target/pictures/`.
  - `front_atom_hides_the_one_behind`, in both orders of the list.
  - `too_large_is_an_error`: 100,000 pixels wide gives `TooLarge`.
  - Without graphics a test prints `skipped: no graphics`. If the variable `METASTUDIO_NEEDS_GRAPHICS` is set, it fails instead.
- [x] **Step 6: Run** `cargo test --release -p meta-view`. Expected: the new tests FAIL.
- [x] **Step 7: Implement `draw.rs` and `scene.wgsl`** after the trial: spheres and cylinders worked out per pixel on flat pieces, depth written by the shader, drawn at twice the size and reduced. The background colour is a parameter, because distant atoms fade into it; without one they do not fade. An outline marks picked atoms, so that colour alone never says it.
- [x] **Step 8: Look at each picture**, then store it. Run the tests again. Expected: PASS.
- [x] **Step 9: Commit** `draw molecules and pick atoms`

### Task 3: The workspace folder

**Files:**
- Create: `rust/crates/meta-app/{Cargo.toml,src/lib.rs,src/workspace.rs,src/error.rs}`
- Test: `rust/crates/meta-app/tests/workspace.rs`

**Interfaces:**
- Consumes: `read_file`, `Molecule::with_likely_connectivity`, `Camera`
- Produces:

```rust
pub struct MoleculeId(u32);            // never used again within a workspace
pub struct Entry { pub id: MoleculeId, pub name: String, pub folder: String, pub file: String,
                   pub charge: Option<i32>, pub multiplicity: Option<u32>,
                   pub origin: Option<MoleculeId>, pub camera: Option<Camera> }
pub struct Workspace;
impl Workspace {
    pub fn create(folder: &Path) -> Result<Self, AppError>;
    pub fn open(folder: &Path) -> Result<(Self, Vec<String>), AppError>;   // and what to tell the user
    pub fn read_only(&self) -> bool;
    pub fn entries(&self) -> &[Entry];
    pub fn add(&mut self, file: &Path) -> Result<MoleculeId, AppError>;
    pub fn change(&mut self, id: MoleculeId, f: impl FnOnce(&mut Entry)) -> Result<(), AppError>;
    pub fn remove(&mut self, id: MoleculeId) -> Result<(), AppError>;
    pub fn molecule(&self, id: MoleculeId) -> Result<(Molecule, Vec<String>), AppError>;
}
pub fn write_whole(path: &Path, content: &[u8]) -> std::io::Result<()>;    // temporary name, then rename
```

`workspace.json` starts with `"format": 1`. Folder names are the molecule's name in small letters, with every character that Windows forbids replaced by `-`, and `-2`, `-3` added if taken. The lock is an operating system lock on `.lock`, by `File::try_lock`.

- [x] **Step 1: Write the failing tests**
  - `opens_again_as_it_was`: taxol and β-carotene added, one renamed, charge and camera set; equal after reopening. The copied files are equal byte for byte to the originals.
  - `same_name_twice`: two different `water.xyz` become `water` and `water-2`; both keep their atoms.
  - `names_of_all_kinds`: `β-Carotin (1).sdf`, `水.xyz`, `con.xyz`, `a:b` typed as a name, and a name of 300 letters.
  - `rebuilds_a_lost_list` and `rebuilds_a_damaged_list`: all molecules are back, and the message says that names, charges and measurements are missing. The damaged file is kept as `workspace.json.damaged`.
  - `newer_format_is_refused`: `"format": 2` gives `AppError::TooNew` and changes nothing on disk.
  - `second_window_only_reads`: a second `open` in another process has `read_only()`, and its `add` is an error. After the first process is ended by force, `open` can write.
  - `failed_write_keeps_the_old_file`: with a folder in place of the temporary file, `change` is an error, `workspace.json` is unchanged, and the next `change` after removing the obstacle saves both changes.
  - `folder_gone`: with the workspace renamed on disk, `change` is an error that names the folder, and creates nothing.
  - `remove_moves_to_trash_folder`: the molecule's folder goes to `.removed/` inside the workspace, so that undo can bring it back in Task 11.
- [x] **Step 2: Run** `cargo test --release -p meta-app`. Expected: FAIL, nothing is defined.
- [x] **Step 3: Implement.** Windows reserves names such as `con`, so these get `-` at the end. `.removed/` is emptied when the workspace is opened for writing, and the removal says so beforehand.
- [x] **Step 4: Run** the same. Expected: PASS.
- [x] **Step 5: Commit** `keep molecules in a workspace folder`

### Task 4: The session and its commands

**Files:**
- Create: `rust/crates/meta-app/src/session.rs`
- Test: `rust/crates/meta-app/tests/session.rs`

**Interfaces:**
- Consumes: `Workspace`, `MoleculeId`, `Camera`, `Scene`, `Look`
- Produces:

```rust
pub enum Command {
    Open(PathBuf), Select(MoleculeId), Rename(MoleculeId, String), Remove(MoleculeId),
    SetCharge { id: MoleculeId, charge: i32, multiplicity: u32 },
    Pick(Picking), Show(Vec<usize>), Hide(Vec<usize>), ShowAll,
    SetCamera(Camera), ShowPicked,
}
pub enum Picking { Only(Vec<usize>), Toggle(usize), Add(Vec<usize>), Clear, Invert }
pub struct Loaded { pub id: MoleculeId, pub molecule: Molecule, pub notes: Vec<String>,
                    pub picked: Vec<usize> /* in order of picking */, pub visible: Vec<bool>, pub camera: Camera }
pub struct Session;
impl Session {
    pub fn new(workspace: Workspace) -> Self;
    pub fn run(&mut self, command: Command) -> Result<(), AppError>;
    pub fn update(&mut self) -> bool;             // takes finished background work; true if something changed
    pub fn is_busy(&self) -> Option<String>;      // what is being read
    pub fn current(&self) -> Option<&Loaded>;
    pub fn scene(&self) -> Option<&Arc<Scene>>;   // made anew only when something in it changed
}
```

Files are read on another thread, which gets a number. `update` drops answers whose number is no longer the latest.

- [x] **Step 1: Write the failing tests**
  - `opening_selects_and_fits`; `state_is_kept_per_molecule`: picked, hidden and camera return when another molecule was selected in between.
  - `late_answer_is_dropped`: select a 50,059-atom molecule, then water at once. After all work is done, water is shown.
  - `radical_opens`: XYZ of NO₂ opens with multiplicity 2 and a note that says so.
  - `ion_opens_with_a_note`: guanidinium as XYZ shows 9 bonds and a note about the charge. After `SetCharge { charge: 1, multiplicity: 1 }` the note names the atoms' charges as unclear, and points to an SDF file.
  - `impossible_charge_changes_nothing`: `SetCharge { charge: 0, multiplicity: 2 }` for water is the engine's error about multiplicity, and the old values stay.
  - `hidden_atoms_cannot_be_picked`, also not by `Invert`.
  - `commands_without_a_molecule_are_errors`, for each command that needs one; `atom_that_does_not_exist_is_an_error`.
- [x] **Step 2: Run** `cargo test --release -p meta-app`. Expected: the new tests FAIL.
- [x] **Step 3: Implement.** A molecule without a given multiplicity gets the lowest one that fits its electrons.
- [x] **Step 4: Run** the same. Expected: PASS.
- [x] **Step 5: Commit** `hold what is selected and picked, and change it by commands`

### Task 5: The window

**Files:**
- Create: `rust/crates/meta-app/src/main.rs`, `src/window/{mod,tree,view,details,messages,theme}.rs`
- Test: `rust/crates/meta-app/tests/window.rs`

**Interfaces:**
- Consumes: `Session`, `Command`, `Renderer`, `Camera`
- Produces: `pub struct Window; impl Window { pub fn new(session: Option<Session>, graphics: egui_wgpu::RenderState) -> Self; pub fn show(&mut self, ui: &mut egui::Ui); }`, and `metastudio-desktop [workspace] [files…]`

Parts as in section 3.1 of the design: tabs at the top, workspace tree left, molecule in the middle, details right, messages below the tabs. Only tabs that work are shown, so this pull request has none of the seven yet, just the view. **(my call)**

- [x] **Step 1: Write the failing tests** with `egui_kittest`, finding controls by their accessible names
  - `opens_a_file_and_lists_it`; `click_picks_an_atom`, whose name appears as `C12` in the details; `shift_click_adds`; `shift_drag_picks_a_box`; `right_drag_moves`; `wheel_zooms`.
  - `everything_by_keyboard`: open, select, rename and remove without a mouse. Arrow keys turn, `+` and `-` zoom, Escape clears the picked atoms.
  - `error_stays_until_dismissed`: a damaged SDF file shows the line number; still there after 100 frames; gone after a click on its button.
  - `removal_asks_first`.
  - `read_only_says_so`, and offers no changes.
  - `no_graphics_is_a_message`: the function that turns a start error into text names the error and the driver, and the program ends with code 1 instead of a panic.
- [x] **Step 2: Run** `cargo test --release -p meta-app --test window`. Expected: FAIL.
- [x] **Step 3: Implement.** Dark at first, white in the settings. The window draws a new frame only if something changed. Settings and recent workspaces go to the folder that the system has for settings. Without a workspace, the first screen offers to make or open one. Files can be dropped on the window.
- [x] **Step 4: Run** the same. Expected: PASS.
- [x] **Step 5: Use it.** Start `target/release/metastudio-desktop` with a new workspace, open all benchmark molecules, and compare a picture of the window with the mock-ups. Try β-Carotin and 水 as file names, the white theme, and the Windows screen reader on tree and messages. Write down here what does not work.
- [x] **Step 6: Commit** `show the workspace in a window`

### Task 6: Three systems, speed, and PR 1

**Files:**
- Modify: `.github/workflows/rust.yml`, `rust/README.md`, `metastudio/docs/superpowers/specs/2027-01-01-desktop-application-design.md` (findings)
- Create: `rust/crates/meta-app/examples/speed.rs`

- [x] **Step 1: Write `speed.rs`.** It opens the window with 443 copies of taxol (50,059 atoms) in one view, turns them for 10 s and prints frames per second, the slowest frame, and the time from the start of the program to the first picture.
- [x] **Step 2: Run** `cargo run --release -p meta-app --example speed`. Expected: at least 60 frames/s and a first picture within 2 s with one molecule. The four views are measured in Task 12. Record the numbers below.
- [x] **Step 3: Extend the workflow.** On Ubuntu, install `mesa-vulkan-drivers` and set `METASTUDIO_NEEDS_GRAPHICS=1`. Keep the limit of 30 minutes; if the run gets near it, build the desktop crates in a job of their own.
- [x] **Step 4: Describe the window in the README**: how to build and start it, what it does so far, and what it does not.
- [x] **Step 5: Run everything**

Run: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --release --locked`
Expected: PASS. Record by how much the suite grew.

- [ ] **Step 6: Open the pull request**, when the author asks for it. A person should open the window on macOS and Linux before the first release; say so in the description.

---

## Pull request 2: proteins

### Task 7: Reading and writing PDB

**Files:**
- Create: `rust/crates/meta-mol/src/io/pdb.rs`, `rust/crates/meta-mol/src/residues.rs`
- Modify: `rust/crates/meta-mol/src/{lib,error,molecule}.rs`, `src/io/mod.rs`
- Test: `rust/crates/meta-mol/tests/pdb.rs`

**Interfaces:**
- Consumes: `near_pairs`, `with_likely_connectivity`
- Produces:

```rust
pub struct Residue { pub chain: String, pub number: i32, pub insertion: Option<char>, pub name: String, pub atoms: Range<usize> }
pub struct FileAtom { pub name: String, pub serial: String }
pub struct Residues { pub residues: Vec<Residue>, pub atoms: Vec<FileAtom> }
impl Residues { pub fn of(&self, atom: usize) -> Option<usize>; }

pub struct PdbOptions { pub model: Option<u32>, pub charge: Option<i32>, pub multiplicity: Option<u32> }
pub struct PdbFile { pub molecule: Molecule, pub residues: Residues, pub notes: Vec<String> }   // Task 8 adds fields
pub fn read_pdb(text: &str, options: &PdbOptions) -> Result<PdbFile, MolError>;
pub fn write_pdb(m: &Molecule, residues: Option<&Residues>) -> Result<String, MolError>;
```

New error: `SeveralModels { models: Vec<u32> }`. `read_file` reads `.pdb` and `.ent`, and `write_file` writes `.pdb`. Until Task 8, bonds and charges come from distances, and a molecule without a given multiplicity gets the lowest one that fits.

- [ ] **Step 1: Write the failing tests.** Small files are written by hand in the test.
  - `reads_1prb`: 851 atoms, 53 residues, one chain `A`; residue 1 is THR, 52 is HIS, 53 is ALA; electrons 3178.
  - `fields_have_fixed_columns`: coordinates that touch, as `-100.123-200.456`; a residue number of −5; an insertion code; 100,000 atoms, where the serial has overflowed to `*****` or `186A0`.
  - `element_from_the_name`: columns 77–78 empty; `CA` in an amino acid is carbon, `CA` as `HETATM` residue ` CA` is calcium, `1HB` is hydrogen.
  - `highest_occupancy_wins`: alternatives A 0.4 and B 0.6 give B and a note that counts them. Equal values give the first.
  - `several_models_ask`: an error that lists them; `model: Some(2)` reads the second; `Some(9)` is an error.
  - `damaged_files`: cut off at every line of a 30-line file, and with every byte of one `ATOM` line replaced in turn; the result is a molecule or an error that names the line, never a panic.
  - `written_and_read_again`: the same atoms, residues, names and bonds; positions within 0.0005 Å.
- [ ] **Step 2: Run** `cargo test --release -p meta-mol --test pdb`. Expected: FAIL.
- [ ] **Step 3: Implement.** Without an element in columns 77–78, the columns of the atom name decide: an element of two letters starts in column 13, one of a single letter in column 14, except for hydrogens with names of four letters.
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Commit** `read and write PDB files`

### Task 8: Bonds and charges of proteins

**Files:**
- Modify: `rust/crates/meta-mol/src/residues.rs`, `src/io/pdb.rs`
- Test: `rust/crates/meta-mol/tests/pdb.rs`

**Interfaces:**
- Consumes: `Residues`, `PdbFile`
- Produces: `pub struct ChargedGroup { pub residue: usize, pub charge: i32, pub guessed: bool }`, `PdbFile::charged: Vec<ChargedGroup>`, `PdbFile::contacts: Vec<(usize, usize, f64)>` (atoms that are not bonded although closer than the sum of their covalent radii, with the distance in bohr), `PdbFile::missing_hydrogens: usize`, and the error `MissingHydrogens { count: usize, first: String }`

Rules:
- The table has, for each of the 20 amino acids and water, the heavy atoms by name, their bonds with order, and the hydrogens of each heavy atom in its usual form. Aromatic rings and the guanidinium group get alternating double bonds, one fixed form, as SDF files do.
- Atoms of these residues are bonded by the table only. Distances are used for everything else.
- C of one residue and N of the next are bonded if they are in the same chain and at most 2.0 Å apart. Otherwise there is a gap, and a note names it. Two SG atoms of cysteine at most 2.5 Å apart are bonded. `CONECT` adds bonds to atoms outside the table.
- **Hydrogens decide the charge.** Lys with 3 on NZ, Arg with 5 on its nitrogens, His with both, and N at the start with 3 (Pro 2) are +1. Asp, Glu, the end with OXT, Cys on SG and Tyr on OH without theirs are −1, unless Cys is in a disulfide.
- In a residue without any hydrogens, which in most X-ray files is every one, charges are those usual at pH 7, and His and single ions without a charge in columns 79–80 are `guessed`.
- Missing hydrogens are those the table expects, for the charge decided above, and the file does not have. `read_file` turns any into `MissingHydrogens`, because a number computed without them would mean nothing. `read_pdb` opens the file and counts them.
- An atom name that the table does not have makes its residue one for distances, with a note. Hydrogens may have old names, such as `1HB` and `HN`.

- [ ] **Step 1: Write the failing tests**
  - `charge_of_1prb`: 0 in total. Positive: 1, 8, 11, 19, 20, 34, 36, 45, 50. Negative: 3, 12, 13, 17, 26, 39, 40, 47, 53. Nothing guessed. His52 is neutral.
  - `bonds_of_1prb`: 856 bonds, as in one molecule of 851 atoms with 6 rings (Trp 2, Phe 2, Tyr 1, His 1; the file has no Pro). No bond between Trp5 and Leu7.
  - `contact_of_1prb`: one contact, O of residue 5 and H of residue 7, 0.68 Å.
  - `every_amino_acid`: 20 tripeptides Gly-X-Gly with hydrogens, made by hand or from a public source that is recorded; each has the right formula, charge and number of double bonds.
  - `both_forms_of_histidine`, `charged_histidine`, `neutral_lysine`, `neutral_aspartic_acid`, `disulfide`, `proline_at_the_start`.
  - `gap_in_a_chain`; `zinc_is_guessed`; `water_is_water`, also as `HOH`, `WAT` and `DOD`; `unknown_residue_by_distance`.
  - `missing_hydrogens_are_counted`: 1PRB without its 432 hydrogens opens with `missing_hydrogens` 432, the same charges, and His52 guessed. `read_file` gives `MissingHydrogens`. With only the hydrogen of Leu7 removed, it is 1 and the error names residue 7.
- [ ] **Step 2: Run** `cargo test --release -p meta-mol --test pdb`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same. Expected: PASS. No expected charge may be changed to make it pass.
- [ ] **Step 5: Commit** `take bonds and charges of proteins from a table`

### Task 9: Proteins on the command line, in Python and in the window, and PR 2

**Files:**
- Modify: `rust/crates/meta-cli/src/main.rs`, `rust/crates/meta-py/src/lib.rs`, `rust/crates/meta-app/src/{workspace,session}.rs`, `src/window/{details,view}.rs`, `rust/README.md`
- Test: `rust/crates/meta-cli/tests/cli.rs`, `rust/crates/meta-py/tests/test_engine.py`, `rust/crates/meta-app/tests/{session,window}.rs`

**Interfaces:**
- Consumes: `read_pdb`, `PdbFile`
- Produces: `--model N` for every command that reads a molecule; `Molecule(path, model=None)` in Python; `Loaded::residues: Option<Residues>`, `Loaded::charged`; `Command::PickResidues(Vec<usize>)`; `Entry::model: Option<u32>`

- [ ] **Step 1: Write the failing tests**
  - CLI `fragments_1prb`: `metastudio fragment 1prb.pdb --goodness 4` succeeds, its terms pass the checks of counts, no cut is at a multiple bond or in a ring, and the JSON file can be read again. If it takes over 5 s, it is `#[ignore]` and the time is recorded.
  - CLI `several_models_ask`: the message names `--model`.
  - Python `test_pdb`: 851 atoms, charge 0.
  - Session `asks_for_the_model`: `Open` gives `AppError::ChooseModel(models)`, and `Command::OpenModel(path, 2)` opens it. The choice is kept in the workspace.
  - Window `shows_the_residue`: the hydrogen of Leu7 shows `H116`, `Leu 7 A`, its name and number in the file. `lists_charged_residues`, with guesses marked. `says_what_is_missing`, for the file without hydrogens, and names the contact of 1PRB. Double click picks the residue.
- [ ] **Step 2: Run** the tests of the three crates. Expected: the new ones FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the full checks of Task 6, step 5, and the Python tests. Expected: PASS.
- [ ] **Step 5: Look at 1PRB in the window**, and compare three residues with the file by hand.
- [ ] **Step 6: Commit** `open proteins from PDB files`, and open the pull request when the author asks for it.

---

## Pull request 3: Find, measurements, several views, undo

### Task 10: Reading the Find language

**Files:**
- Create: `rust/crates/meta-app/src/find/{mod,parse}.rs`
- Test: `rust/crates/meta-app/tests/find.rs`

**Interfaces:**
- Consumes: `Element`
- Produces:

```rust
pub enum Atoms { All, These(Vec<Name>) }
pub enum Name { Number(usize) /* from 1, as typed */, Symbol(Element) }
pub enum Find {
    GoTo(Vec<Name>), Distance([usize; 2]), Angle([usize; 3]), Dihedral([usize; 4]),
    Bond([usize; 2]), Connected(usize), Near([f64; 3]),
    Property { at: [f64; 3], surface: usize }, SubVolume { low: [f64; 3], high: [f64; 3], surface: usize },
    Interpolated { at: [f64; 3], surface: usize },
    ShowAll(Atoms), ShowOnly(Atoms), HideAll(Atoms), Show(Vec<usize>), Hide(Vec<usize>),
    Formula, AtomCount(Atoms), ElectronCount(Atoms),
    Pick(Vec<Name>), ClearPick, InvertPick, HideUnpicked,
    Residues { chain: Option<String>, which: Vec<ResidueName> },
}
pub enum ResidueName { Number(i32), Name(String) }
pub fn parse(line: &str) -> Result<Vec<Find>, FindError>;   // several with `list`
pub struct FindError { pub word: String, pub place: Range<usize>, pub message: String }
```

- [ ] **Step 1: Write the failing tests**
  - `every_word_of_the_guide`: one line and its result for each of the 22 words.
  - `every_word_with_a_wrong_line`: for each, a wrong number or kind of arguments; the error names the word and says what is needed, for example "dist needs exactly two atoms, found 3".
  - `whole_numbers_are_coordinates_for_near`: `1,2,3,near`. `intrep_and_interp` are the same.
  - `small_letters_and_spaces`: ` C , O,pick `, `cl,pick`.
  - `list_of_commands`: `c, hideall, 1, 2, dist, list` gives two, as Java splits them.
  - `residues`: `12, res`; `12, 15, res`; `lys, res`; `A, 12, res`; `-5, res`.
  - `zero_is_an_error` with a hint that atoms count from 1; `same_atom_twice_is_an_error`, as in Java; `unknown_word`; `empty_line` does nothing.
  - `never_panics`: 10,000 random lines from a fixed seed, made of words, numbers, commas and arbitrary letters.
- [ ] **Step 2: Run** `cargo test --release -p meta-app --test find`. Expected: FAIL.
- [ ] **Step 3: Implement.** The last word decides; if it is no keyword, the whole line is `GoTo`.
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Commit** `read the Find language`

### Task 11: Running Find, measurements, undo

**Files:**
- Create: `rust/crates/meta-app/src/find/run.rs`, `src/measure.rs`, `src/undo.rs`
- Modify: `rust/crates/meta-app/src/{session,workspace}.rs`
- Test: `rust/crates/meta-app/tests/{find,undo}.rs`

**Interfaces:**
- Consumes: `parse`, `Find`, `Command`
- Produces:

```rust
pub enum Measurement { Distance([usize; 2]), Angle([usize; 3]), Dihedral([usize; 4]) }
impl Measurement { pub fn value(&self, m: &Molecule) -> Option<f64>; }   // Å or degrees; None where undefined
pub enum Answer { Nothing, Text(String), Value { value: f64, unit: &'static str, text: String }, Atoms(Vec<usize>) }
// Command gains: Measure(Measurement), RemoveMeasurement(usize), GoTo(Vec<usize>)
impl Session {
    pub fn find(&mut self, line: &str) -> Result<Answer, AppError>;
    pub fn undo(&mut self) -> Option<String>;  pub fn redo(&mut self) -> Option<String>;   // what was undone
    pub fn together<T>(&mut self, name: &str, f: impl FnOnce(&mut Self) -> Result<T, AppError>) -> Result<T, AppError>;
}
```

`run` now returns `Result<Answer, AppError>`. Turning and zooming by hand are not undone; `GoTo` is, as in Java. Opening and removing a molecule are undone as well.

- [ ] **Step 1: Write the failing tests**
  - `measurements_agree_with_the_formula`: water at a known geometry; dihedral angles of both signs, and 180°; three atoms in a line give `None` and the text "not defined".
  - `each_word_on_taxol`: for every word, the answer or the changed state. Distance and dihedral angle are compared with values worked out separately from the file's coordinates in the test. `c, atomcount` is 47, `formula` is C47H51NO14, `eleccount` is 452.
  - `words_for_surfaces_say_there_is_none`.
  - `wrong_line_changes_nothing`, also if only the second command of a `list` is wrong.
  - `residues_of_1prb`: `lys, res` picks 8 residues; `B, 12, res` says that there is only chain A; on taxol `12, res` says that the molecule has no residues.
  - `undo_restores_everything`: 500 random commands from a fixed seed, as many undos, and the state equals the first one exactly; as many redos, and it equals the last.
  - `undo_brings_back_a_removed_molecule`, with its file, name, charge and measurements.
  - `a_list_is_one_undo`; `a_new_command_ends_redo`; `a_failed_command_leaves_no_undo`.
  - `measurements_are_kept` after the workspace is reopened.
- [ ] **Step 2: Run** `cargo test --release -p meta-app`. Expected: the new tests FAIL.
- [ ] **Step 3: Implement.** Each command returns the command or saved state that reverses it. `GoTo` centres the atoms and fits them to three quarters of the view, as in Java. Keep at most 1,000 entries.
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Commit** `find, measure and undo`

### Task 12: Find line, labels, several views, and PR 3

**Files:**
- Create: `rust/crates/meta-app/src/window/{find,measure}.rs`
- Modify: `rust/crates/meta-app/src/window/{mod,view,details,tree}.rs`, `src/session.rs`, `rust/README.md`, `rust/crates/meta-app/examples/speed.rs`
- Test: `rust/crates/meta-app/tests/window.rs`

**Interfaces:**
- Consumes: `Session::find`, `Measurement`, `Renderer::draw(view, …)`
- Produces: `Command::{SetViews(u8), LinkViews(bool), SetLabels(Labels)}`, `Session::save_picture(&self, path: &Path, background: Option<[f32; 3]>) -> Result<(), AppError>`, `pub struct Labels { pub symbol: bool, pub number: bool }`, `Loaded::cameras: [Camera; 4]` in place of `camera`, and the Measure tab, the first one

- [ ] **Step 1: Write the failing tests**
  - `find_line_answers`: typing `1, 2, dist` and Enter shows the length, the dashed line and the entry in the list. An error marks the word that was not understood, and the line stays as typed.
  - `arrow_up_brings_back_lines`; `example_goes_into_the_line`; `ctrl_f_goes_to_the_line`.
  - `picked_atoms_are_measured`: with 2, 3 or 4 picked, the matching button is offered, in the order of picking.
  - `views_turn_together_or_alone`; `picking_in_one_shows_in_all`.
  - `saves_a_picture` as PNG with a dark, white or no background, with the measurements and labels that are shown, and never over an existing file without asking.
  - `a_label_behind_an_atom_is_hidden`; above 2,000 visible atoms only picked ones get labels, and the window says so.
  - `ctrl_z_and_ctrl_y`, with the name of what they undo in the menu. In a text field they belong to the text.
- [ ] **Step 2: Run** `cargo test --release -p meta-app --test window`. Expected: the new tests FAIL.
- [ ] **Step 3: Implement.** The four views start from the front, the side, above, and an oblique direction.
- [ ] **Step 4: Run** the full checks of Task 6, step 5. Expected: PASS.
- [ ] **Step 5: Measure** with `speed.rs` and four views. Expected: at least 60 frames/s with 50,059 atoms on the author's laptop. Record the number below.
- [ ] **Step 6: Compare with the Measure mock-up**, then commit `add the Find line, measurements and several views`. Open the pull request when the author asks for it.

---

## Pull requests 4 to 12, in outline

Each row names what other pull requests rely on. Section numbers refer to the design, which has the full rules; its acceptance table applies.

| PR | Branch | Adds | Fixed interfaces | Done when |
|---|---|---|---|---|
| 4 | `desktop/fragments` | Fragments tab (3.3), schemes, drafts. In `meta-mta`: R-goodness after a change without building everything anew | `Scheme { id, molecule, name, set: FragmentSet }`; `Draft { mains: Vec<AtomSet> }`; `preview(&Molecule, &Draft, &Change) -> Preview { before, after, added_by_units, added_by_clashes, dropped }`; `Change::{Add, Remove, New, Delete}` | Each preview equals `FragmentSet::new` for the same fragments, over 200 random changes; within 0.1 s for taxol; measured for 1PRB; a saved scheme works with `--fragments` |
| 5 | `desktop/jobs` | `meta-jobs`, `metastudio job`, Calculations tab (3.5, 5), Mulliken charges as labels, a warning on network drives. SDF writing and V3000 | `Request`, `Event`, `JobFolder::{create, state, events_since}`, `State::{Waiting, Running, Finished, Stopped, Failed(String)}`, `Queue`; `write_sdf(&Molecule) -> String` | Energies equal those of the command line to the last digit; the window ended by force during an optimization loses no step, on all three systems; the engine ended by force is noticed within 2 s |
| 6 | `desktop/build` | Build tab (3.2). In `meta-mol`: editing, hydrogens, groups, tidying | `Edit` with an exact reverse; `fill_hydrogens(&Molecule, Option<&Residues>) -> Filled { molecule, added, guessed }`; `tidy(&Molecule, &[usize])` | Ethanol, benzene, glycine and the OH of the mock-up reach the energies of public geometries; 500 random edits undone give the same molecule to the last digit; 1PRB without its hydrogens gets all of them back, with the same charge except for guessed residues |
| 7 | `desktop/compare` | Compare tab (3.4), CSV | `Comparison::of(&[Scheme], &[JobFolder])` | No error is shown without a full calculation with the same settings; a changed grid or threshold counts as different |
| 8 | `desktop/surfaces` | Orbitals kept by the engine, potential at chosen points, Surfaces tab (3.7), `prop`, `subvol`, `interp` | `orbitals.bin` with a version; `surface(&Grid, value) -> Mesh`; `metastudio job` kind `surface` | The density of a hydrogen atom at a given value lies within one grid spacing of the formula's radius; a cube file written and read gives the same surface; see-through surfaces are tried first |
| 9 | `desktop/scripts` | Script tab (3.8), control of the window (3.9) | `ms.window()`; requests name a `Command`; protocol version 1 | Every `Command` has a Python test; a program without the key is refused; a run is one undo; a script ended by force leaves a workspace that opens |
| 10 | `desktop/panels` | Panels of scripts | `window.panel(title)`, `panel.number`, `panel.list`, `panel.button`, `panel.text`, `panel.plot`, `panel.wait()` | The example of the mock-up runs; Stop removes the panel |
| 11 | `desktop/formats` | MOL2, cube, Gaussian and GAMESS (7) | `read_file` and `write_file` know them | Real files of each program from public sources, recorded; damaged files name the line |
| 12 | `desktop/install` | Programs to install for the three systems | none | Installed and used by a person on each system; the engine is found beside the window |

**To settle when its turn comes**, since an early guess would be worth little: whether signing the programs of pull request 12 is wanted, which costs money on Windows and macOS. This is the author's decision.

**How they depend on each other.** 4 needs 2 for residues and 3 for undo. 5 needs 4 for schemes. 6 needs 5 to optimize. 7 needs 4 and 5. 8 needs 5. 9 needs all commands before it, 10 needs 9. 11 and 12 could come at any time after 8 and 5.

## Results

Measured on a laptop with an Intel i9-13900H and its built-in graphics, Windows 11, in a window of 1280 by 800. Drawing was measured three times, the rest once.

| Measurement | Required | Found |
|---|---|---|
| Reading 50,059 atoms, bonds from distances | 1 s | 0.10 s; the whole `fragment` command 0.72 s, 10.3 s before |
| Frames/s, 50,059 atoms, one view | 60 | 138 to 160, the slowest frame 10.8 ms; the card finishes each frame before the next begins |
| Frames/s, 50,059 atoms, four views | 60 | |
| First picture, 113 atoms | 2 s | 0.9 s at the first start, 0.2 to 0.6 s after that |
| `metastudio fragment 1prb.pdb --goodness 4` | none | |
| Growth of the everyday suite per pull request | 5 s | Pull request 1: 5.2 s, with the start of `cargo` |

### Changes to the plan in pull request 1

| Planned | Built | Why |
|---|---|---|
| Pairs of near atoms ordered by the first atom | By the second, then the first | The bonds keep the order that they had |
| `Renderer::new` takes a format | It always draws in `Rgba8Unorm` | Window and saved pictures are the same |
| Pictures may differ in 1% of their pixels | 0.5%, and outlines and sticks are counted | 1% would have missed an outline that is not drawn |
| `Window::new(session, graphics)` | `Window::new(settings, graphics, choose)`, where graphics may be missing | Tests need no graphics card and no dialog of the system |
| Opening a file is one step | It is read on another thread, and errors come through `take_errors` | The window never waits |
| | Molecule folders that the list does not have are taken back in | A lost list loses no molecule |
| | `Molecule::formula`, and the formula in the list | The mock-ups show it |

### What was found while using it

- Opened with all eight benchmark molecules in XYZ and SDF files, `β-Carotin.sdf` and `水.xyz`. Names are drawn in both scripts.
- Windows is told the name, kind and state of every control, as a screen reader would ask for them. **Nobody has listened to it with a screen reader yet.**
- At rest the window takes about 1% of one processor core, and 335 MB of memory with ten molecules.
- A second window on the same workspace only reads, and says so.
- Atoms cannot be picked one by one with the keyboard until the Find line of pull request 3.
- The system's file dialog does not stay in front of the window.
- The window has no icon of its own yet.
- It has not been opened on macOS or Linux.
