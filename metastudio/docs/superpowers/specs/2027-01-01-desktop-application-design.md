# Desktop application: design

Status: written 2027-01-01, approved 2027-01-02. [Implementation plan](../plans/2027-01-02-desktop-application.md)

Changed 2027-01-02, as decided by the author: molecules can be built and edited (section 3.2), scripts can control the window (section 3.9), and PDB files come second in the order of work.

This is project 4 of the [overall design](2026-12-25-metastudio-rust-design.md), section 8. Items marked **(my call)** were chosen by Claude, not by the author. Change any of them.

## 1. Intent

The 2009 article [1] describes MeTA Studio as a programmable workplace for computational chemists, above all for large molecules. The Rust version has the engine, the optimizer and the molecular tailoring approach (MTA), but only as a command and a Python package. This project gives them a window.

What the window adds over the command line is **judgement about fragments**: see where a scheme is weak, change it by hand, know at once what the change does, and compare schemes before spending hours on one.

### Goals

1. Open or build a molecule, fragment it, correct the fragments by hand, compute it and see the result without leaving the window.
2. Show what each change to a fragment does to R-goodness, the weakest atom and the cost before it is made.
3. Follow calculations that take hours or days, and never lose one because a window closed.
4. Stay fluid with tens of thousands of atoms on a laptop with built-in graphics.
5. Keep everything in plain files that the command line and Python can use as well.
6. Let a Python script do in the window what the user can do there.

### Left out of the first version

- Force fields, as already decided. A built molecule gets a reasonable shape by rule and is then optimized with the engine.
- Building proteins from their sequence.
- Moving pictures of vibrations. Wavenumbers and the zero-point energy are listed.
- Chat and federation, the notebook, the workbook and the bundled renderers, as already decided.
- Ribbons and other protein drawings. Proteins are shown as atoms and bonds.
- Calculations on other computers.
- Opening old Java workspaces or running BeanShell scripts. Molecule files inside old workspaces can be opened.

### What would make this a failure

- A number on the screen that belongs to another geometry, method or scheme than the one shown.
- An estimate that looks like a result.
- A lost calculation.
- Something the window can do that leaves no file, so that nobody can repeat it.
- An edit that changes a molecule on which results depend.

## 2. Approaches

### Interface

| Approach | Trade-off | Decision |
|---|---|---|
| `wgpu` with `egui` | One language, one small program, and 3D and controls in the same window. `egui` changes its interface often, and looks less like other programs of the system | **Chosen (my call)**, after the [trial](2026-12-25-metastudio-rust-design.md#technology-my-call) |
| Web page in a desktop shell | Rich controls and text, but a second language, and every atom passes between two worlds | Rejected |
| Qt from Rust | Mature controls, but a large C++ dependency that is hard to install on Windows, and licence terms to follow | Rejected |

### How scripts reach the window

| Approach | Trade-off | Decision |
|---|---|---|
| Python inside the window's process | Direct, but a script that hangs or crashes takes the window along, and the window depends on one version of Python | Rejected |
| Files that the window reads | Nothing new to build, but slow, and a script gets no answers | Rejected |
| A connection between the window and a separate Python process | A protocol to keep stable, but scripts use the user's own Python, get answers, and can be stopped | **Chosen (my call)** |

### How the window and the engine talk

| Approach | Trade-off | Decision |
|---|---|---|
| Engine inside the window's process | Simplest, but a crash takes the window along, and closing the window ends the calculation | Rejected |
| Separate process, messages through a pipe | Used in the trial and works, but closing the window breaks the pipe | Rejected |
| Separate process that writes to a folder, which the window reads | A short delay, but the calculation survives the window, and the record is there by itself | **Chosen (my call)** |

### Layout

One window with a tab per task. Six tabs were shown to the author as mock-ups, and the author asked for this design from them. Build is the seventh and was added afterwards. The Java version's many free windows inside one desktop were not taken up: on a laptop they hide each other.

## 3. The window

The pictures are mock-ups. The molecule, fragments, R-goodness, costs, times, errors and optimization steps in them come from the Rust engine. The orbital and the panel of the script are sketches, the OH group was added by rule, and the Calculations picture shows the final geometry rather than that of step 12.

### 3.1 What all screens share

- **Top:** the seven tabs and the Find line, which works on every screen. Its answer appears beside it.
- **Left:** the workspace. Below each molecule are its schemes, calculations and surfaces.
- **Middle:** the molecule. Dragging turns it, the wheel zooms, dragging with the right button moves it. A click picks an atom, Shift adds to the picked atoms, and Shift with dragging picks all in a box.
- **Right:** details and actions for what is selected.
- **Bottom:** the running calculation. It stays visible on every screen.

Rules:

- What is selected, picked, hidden and turned is the same on all tabs. Changing the tab never changes the molecule.
- Atoms count from 1, and an atom is always written with its symbol, as H82.
- Lengths are in Å, energies in hartree, small differences in millihartree (mEh), gradients in hartree/bohr.
- An estimate is always labelled as one.
- Colour never carries meaning alone: fragments also have numbers, and R-goodness is also in the list. The colours must be tellable apart with the common forms of colour blindness.
- Everything can be reached with the keyboard.
- Dark background by default, with a white one in the settings. Saved pictures can have either, or none. **(my call)**
- Every error says what happened and what to do, in place, and stays until it is dismissed or solved.

### 3.2 Build

![Build](2027-01-01-desktop-screens/1-build.png)

What the Java editor could do stays: single atoms, chains, rings, templates, other elements and bond types, removal, moving a part, and exact distances and angles.

- **Atom** replaces the atom that is clicked, or adds one in empty space. **Chain** draws carbon atoms. **Ring** adds rings of 3 to 8 atoms, flat or not, and can attach them to an atom or a bond.
- **Group…** has ready pieces: common functional groups, benzene and other frequent rings, amino acids, and water. Parts of the user's own molecules can be added to the list.
- **Bond** changes single, double, triple and aromatic, and joins or separates two atoms. Only bonds that the two elements can have are offered.
- **Move** shifts or turns the picked atoms. Two picked atoms can have an exact distance, three an angle, four a dihedral angle. The side with fewer atoms moves. In a ring, where neither side can move alone, the field is locked and says why.
- **Fill up with hydrogen** keeps the number of bonds right for element, charge and bonds, and is on at first. It can be used once on a molecule read from a file.
- New atoms come at the usual distance, sum of the covalent radii, and the usual angles, turned so that they come least close to others.
- **Tidy up** corrects distances, angles and atoms that are too close, in the picked part or the whole molecule. It works by rule and gives no energy, so it is no force field. **(my call)** A picked part leaves the rest in place.
- The formula, charge and unpaired electrons are always visible. A combination that cannot exist is marked and cannot be calculated.
- **A molecule with schemes or results is never changed.** The first edit makes a new molecule that names its origin.
- New atoms get the next free numbers, and a replaced atom keeps its number. Removing an atom lowers the numbers after it, and the window says so once. Measurements stay with their atoms.
- Until it is optimized, a built molecule is marked as drawn. A calculation other than an optimization is possible, with a warning.

### 3.3 Fragments

![Fragments](2027-01-01-desktop-screens/2-fragments.png)

- **Fragment…** asks for the R-goodness (4 Å at first) and, if wanted, the most atoms per fragment, and runs the rule-based fragmenter. The user can also start with no fragments.
- Each atom has the colour of the fragment in which its R-goodness is best. Selecting a fragment shows all its atoms and caps at full strength and dims the rest, so overlaps become visible.
- **Colour by R-goodness** uses a scale that starts at the lowest value and ends at 7 Å.
- With atoms picked, the right side shows what adding them to the selected fragment would do: R-goodness, weakest atom and cost, before and after. Nothing changes until the button is pressed. The same holds for removing atoms and for a new fragment.
- In a protein, whole residues can be picked at once.
- **Picked atoms are completed to whole units**, by the rules of section 6.1 of the overall design, and the added atoms are marked. The engine refuses a cut ring or double bond, so the window does not offer one.
- If the engine has to enlarge a fragment because caps clash, or drops one that lies inside another, the preview says so.
- **Weakest atoms** lists the atoms with the lowest R-goodness and their fragments. A click goes to the atom. A switch leaves out atoms with only one bond.
- Undo and redo go back to the opening of the scheme.
- An unfinished scheme, with atoms in no fragment, is kept as a draft. It shows how many atoms are missing, picks them on request, and cannot be calculated.
- **Estimated time** appears only if this computer has already timed the same method and basis set for this molecule. Otherwise only the cost, as a share of the whole molecule, is shown.
- A scheme that results depend on is never overwritten. Changing it makes a new one.
- A scheme belongs to one geometry. It can be copied to another geometry of the same molecule, such as the optimized one, where R-goodness is worked out again.
- With more fragments than colours that can be told apart, about eight, colours repeat, but not between fragments that share atoms as far as possible. The numbers stay unique.

### 3.4 Compare

![Compare](2027-01-01-desktop-screens/3-compare.png)

- Two or more schemes of one molecule side by side, with the same view and the same colour scale.
- The table has R-goodness with its atom, fragments, largest fragment, estimated cost, measured time, energy error and gradient error.
- **Errors are differences from our own calculation of the whole molecule** at the same geometry, method, basis set, grid and thresholds. If there is none, the columns stay empty and a button offers to calculate it.
- Times are compared only if they come from the same computer and number of threads. Others are shown with a mark that says so.
- **Save table…** writes CSV with all digits, and the settings in the first lines.

### 3.5 Calculations

![Calculations](2027-01-01-desktop-screens/4-calculations.png)

- **New calculation…** asks for the kind (energy, gradient, optimization, frequencies, orbitals), the whole molecule or a scheme, the method, the basis set, charge and multiplicity. Further settings are folded away, with the engine's own defaults. A scheme with unpaired electrons also needs the atoms that carry them, which can be picked. The window shows the number of basis functions, and the equivalent command to copy.
- Calculations run one after the other, because one already uses all processor cores. Waiting ones can be reordered and removed.
- An optimization shows energy, change and largest gradient per step, two plots, and the geometry. The view follows the newest step until the user selects another one.
- With fragments, it also shows how many terms of the present step are done, and marks steps at which the fragments changed, since energies before and after are then not comparable.
- A single calculation of a whole molecule reports nothing until it is done. Only the elapsed time is shown, not an invented percentage.
- **Stop after this step** ends an optimization cleanly. **Stop now** ends any calculation at once. A stopped optimization can go on later.
- Frequencies are listed with the zero-point energy and the engine's warnings. Before a start from a geometry that is not optimized, the window says so.
- A failed calculation shows the engine's own message. The full output can be opened.
- A finished optimization adds its geometry to the workspace as a new molecule that names its origin. The first one stays.

### 3.6 Measure

![Measure](2027-01-01-desktop-screens/5-measure.png)

- One, two or four views of the same molecule, turned together or separately.
- Distances, angles and dihedral angles are added with Find or by picking atoms, and follow the geometry while an optimization plays.
- Labels: symbol, number, and Mulliken charge once a calculation provides one.
- A short list of Find examples. A click puts one into the Find line.

### 3.7 Surfaces

![Surfaces](2027-01-01-desktop-screens/6-surfaces.png)

- Orbitals, electron density, and the electrostatic potential as colours on the density surface. Cube files of other programs can be shown in the same way.
- The list names orbitals from HOMO and LUMO, with occupation and energy. Unrestricted calculations have two lists, alpha and beta.
- The surface value has a slider, and can be typed.
- **Orbitals, density and potential come only from a calculation of the whole molecule.** MTA gives an energy and its derivatives, not orbitals of the whole. The screen says so instead of showing an empty list without a reason.
- Solid or see-through surfaces. Save as picture or cube file.

### 3.8 Script

![Script](2027-01-01-desktop-screens/7-script.png)

- A plain editor with line numbers and coloured Python, Run, Stop and the output. Other editors can be used: the window notices when the file changes.
- Scripts run in the user's own Python with the `metastudio` package. If either is missing, the screen shows the command that installs it. The window does not bring its own Python. **(my call)**
- A script runs as its own process, in the workspace's `files` folder. The menu of a molecule copies its path for use in a script.
- What a script writes there appears in the workspace under Files. Opening a molecule or scheme from there adds it. Only a script that asks the window adds things directly.
- Scripts that do not use the window run unchanged on the command line.

### 3.9 Scripts that control the window

`ms.window()` gives the window that started the script. Through it a script can do what the user can:

| Part | Examples |
|---|---|
| Workspace | list, add, rename and select molecules, schemes, results |
| View | turn, zoom, hide, colour each atom by a value, label, one to four views, save a picture |
| Find | `window.find("23, 24, dist")` returns the distance |
| Picking | read and set the picked atoms, ask the user to pick some |
| Building and fragments | the commands of both screens |
| Calculations | add to the queue, wait, read the result |
| Panels | the script's own fields, lists, buttons, text and plots, on the right side |

- **Panels replace the windows that Java scripts could open.** They are made of ready parts, so they look like the rest and work on all systems. **(my call)**
- Every action is the same command as for a click, with the same checks and the same errors. Errors arrive in Python as exceptions.
- All changes of one run can be undone together.
- The user can go on working meanwhile. If a script refers to something the user has removed, it gets an error.
- **Stop** ends the script, its panel and its connection. Nothing that it did is half done. Calculations it put in the queue stay there.
- Deleting from the workspace needs the user's yes in the window, also when a script asks for it. **(my call)**
- Without a window, `ms.window()` raises an error that says how to run the script.
- Only a script that the window has started can connect. The connection stays inside the computer, and needs a key that the window makes anew for each run and hands only to that script. Other programs, and pages in a browser, cannot use it.
- The protocol carries a version. A package that does not fit the window says which of the two to update.

### 3.10 The Find language

All words of the 2008 guide [2] stay: `dist`, `ang`, `dihed`, `bond`, `conn`, `near`, `prop`, `subvol`, `interp`, `showall`, `showonly`, `hideall`, `show`, `hide`, `formula`, `atomcount`, `eleccount`, `pick`, `clearpick`, `invertpick`, `hideunpicked` and `list`.

- **Atoms count from 1, not from 0.** Everything else in the Rust version does, and so do most file formats. Old Find lines with atom numbers therefore mean the next atom. **(my call)**
- The keyword decides what the numbers before it mean. Java decides from the numbers, so `1,2,3,near` is not understood there.
- The guide prints `intrep`, and the program knows only `interp`. Both work.
- Symbols can be written small or large. Spaces do not matter.
- A wrong line changes nothing. The answer names the word that was not understood.
- It works on the selected molecule.
- New: `res` picks residues of a protein, such as `12, res`, `12, 15, res` or `lys, res`, by the numbers and names in the file. With several chains, `A, 12, res` names the chain. **(my call)**
- Showing, hiding and picking can be undone.

## 4. Files

A workspace is a folder. Nothing is kept elsewhere except settings and the list of recent workspaces. **(my call)**

```
carotenoids/
  workspace.json              order, names, views, measurements, charges, what belongs to what
  beta-carotene/
    molecule.sdf              as opened, unchanged, in whatever format it had; built ones as SDF
    schemes/4A.json           as written by `metastudio fragment --out`
    drafts/…                  unfinished schemes
    jobs/0001-optimize/       section 5
  scripts/scan-goodness.py
  files/                      anything else, such as what scripts write
```

- Files are copied into the workspace, so that a moved original breaks nothing.
- Everything except `workspace.json` is readable by the command line and Python as it is. If `workspace.json` is lost or damaged, the window rebuilds it from the folders and says what is missing, such as names, measurements and charges that were typed in.
- A built molecule has its positions rounded to the four decimals of SDF when it is saved, and the window then uses these. What it shows is thus exactly what the command line reads.
- SDF in its usual form ends at 999 atoms. Larger built molecules use its newer form, V3000, which is then read as well.
- Files are written under a temporary name and then renamed, so that a crash leaves the old version.
- Files from a newer version of the program are refused with that reason, never half read.
- One window at a time can change a workspace. A second one opens it for reading.
- Changes are saved at once. There is no Save button.

## 5. Calculations as folders

`meta-jobs` describes a calculation, starts it, and reads its folder. The engine process is the command-line program itself, with a new command `metastudio job <folder>`.

| File | Written by | Content |
|---|---|---|
| `job.json` | window | The full request: kind, settings, and the molecule with positions in full precision, charge and multiplicity. It also repeats the calculation by hand |
| `fragments.json` | window | A copy of the scheme, so that later changes cannot touch it |
| `events.jsonl` | engine | One line each for start, term done, step done, warning and end |
| `history.jsonl` | engine | Steps of an optimization, in the present format |
| `result.json` | engine | The present run record |
| `orbitals.bin` | engine | Coefficients, energies and occupations, if asked for |
| `output.txt` | engine | Everything it printed, errors included |
| `running` | engine | Locked while the engine lives |
| `stop-after-step`, `stop-now` | window | Empty files that ask the engine to stop |

- **The molecule is in `job.json`, not in a molecule file.** SDF keeps four decimals, which is enough to change the energy.
- **State comes from the files.** The lock is held: running. `result.json` exists: finished. Neither: stopped or failed, and the last event or `output.txt` says why. The operating system drops the lock however the engine ends, so a dead calculation cannot look alive.
- The window looks at the running folder five times a second.
- A separate thread of the engine looks for `stop-now` and ends the process. The window thus never has to end a process by number, which could be another program's.
- Stopping between steps, and after a term with MTA, uses the hooks that the engine has now.
- **Closing the window** with calculations running asks: keep them running, or stop them. When they keep running, the waiting ones start once the window is open again, and the question says so.
- Requests and events carry a format version.
- Workspaces belong on a local disk. Locks are unreliable on some network drives, so the window warns there.

## 6. Parts

| Crate | New | Responsibility | Depends on |
|---|---|---|---|
| `meta-mol` | extended | Formats (section 7), residues, and building: hydrogens, groups, moving parts, tidying | none |
| `meta-jobs` | yes | Requests, events, folders, queue, state | `meta-mol` |
| `meta-view` | yes | 3D drawing, cameras, picking, surfaces. No controls | `meta-mol`, `wgpu` |
| `meta-app` | yes | Workspace, screens, Find, undo, the connection for scripts | `meta-mol`, `meta-mta`, `meta-jobs`, `meta-view`, `egui` |
| `meta-cli` | extended | The `job` command | as now, `meta-jobs` |
| `meta-py` | extended | `ms.window()`, building, editing fragments | as now |

- `meta-app` uses `meta-mta` directly, for fragments, R-goodness and cost. It never links the integral or SCF crates.
- Everything the user can do is a command with an undo. Buttons, keys and Find all make the same commands. Scripts make them too. Most tests can thus run without a window.
- Anything that can take longer than a frame runs on another thread. An answer that arrives after the user has moved on is dropped.
- `meta-view` is separate so that pictures can be made and tested without a window.
- The versions of `egui` and `wgpu` are fixed and raised on purpose.

### What the engine still needs

The screens need these, and the engine does not have them today:

1. The `job` command with events. Progress is now only printed for people.
2. Orbitals kept after a calculation. Run records have no coefficients or orbital energies.
3. A way to the grid values of orbitals, density and potential from outside the library. Neither the command nor Python has one.
4. The potential at chosen points. It is now computed at every point of a box, which is slow for large molecules. On the surface alone, far fewer points are needed.

## 7. File formats

| Format | Read | Write |
|---|---|---|
| XYZ, MOL, SDF | exists | exists or is completed |
| PDB | Coordinates, element, residues, chains; bonds and charges as below | yes |
| MOL2 | yes | yes |
| Cube | yes | exists in the library |
| Gaussian and GAMESS input | geometry, charge, multiplicity | yes, with an editable method line |
| Gaussian and GAMESS output | geometries, energies, final gradient | no |

- A PDB file with several models asks which one. With alternative positions, the one of highest occupancy is used, and the window says so.
- **Bonds and charges in proteins** come from a table of the 20 usual amino acids, the chain ends and water, and from `CONECT`. Anything else is worked out from distances, as today. The table is needed because a PDB file has no double bonds, and the engine now recognizes only ammonium and carboxylate charges, not that of arginine or histidine. Without right charges, a protein cannot be fragmented.
- The hydrogens in the file decide whether an acid or base is charged. The window lists the charged residues, so that the user can check them.
- Missing hydrogens are never added silently. The window says how many are missing. From pull request 6 on, it offers to fill them up, with the usual charges at pH 7. Their positions are set by rule and the residues whose charge is a guess, such as histidine, are named.
- Atoms that a file numbers differently, as PDB can, still count by their order in the file. The file's own number is shown in the details.
- Every reader is tested with damaged files: an error names the line, and nothing crashes.

## 8. Order of work

Each line is one pull request, useful alone. The plan divides them further.

| # | Pull request | Afterwards one can |
|---|---|---|
| 1 | Window, workspace, 3D view, picking; XYZ, MOL, SDF | look at molecules. The automatic checks build it on Windows, macOS and Linux |
| 2 | PDB, with residues, chains, bonds and charges | look at proteins, and fragment them on the command line |
| 3 | Find, measurements, several views, undo | measure and select as in 2008 |
| 4 | Fragments | make and correct schemes, and use them on the command line |
| 5 | `meta-jobs`, the `job` command, Calculations | compute everything from the window |
| 6 | Build: atoms, bonds, hydrogens, groups, moving, tidying | draw a molecule and optimize it, and complete a protein without hydrogens |
| 7 | Compare | choose between schemes |
| 8 | Orbitals in the engine, Surfaces | see orbitals, density and potential |
| 9 | Script: editor, running, control of the window | automate all of the above |
| 10 | Panels of scripts | give a script its own fields and buttons |
| 11 | MOL2, cube, Gaussian, GAMESS | bring in other data |
| 12 | Installable programs for the three systems | give it to others |

Build comes after Calculations, because a drawn molecule is of little use until it can be optimized. Undo and commands exist from 3 on, and Build and Script rest on them.

## 9. Acceptance

| Check | Requirement |
|---|---|
| Same numbers | R-goodness, cost, energies and gradients in the window equal those of the command line for the same files |
| Speed of drawing | At least 60 frames/s with 50,000 atoms in four views on the author's laptop. The trial reached 327 with smoothed edges |
| Speed of editing | The preview of a changed fragment within 0.1 s for taxol (113 atoms). Measured for 1PRB as well, without a promise, and the window never waits for it |
| Start | First picture within 2 s |
| Calculations survive | After the window is ended by force during an optimization, the engine goes on, and a new window shows all its steps |
| Engine failures | After the engine is ended by force, the window says so within 2 s, and the optimization can go on from its last step |
| Workspace | Ending the window at any moment loses at most the last change |
| Find | Every word of the guide has a test with its example, and one with a wrong line |
| Proteins | 1PRB opens with the right residues and total charge, can be fragmented, and no charge is guessed without saying so |
| Building | Ethanol, benzene, glycine and the OH of the Build picture, drawn with the tools and optimized, reach the same energy as from a public geometry, if they reach the same minimum |
| Editing is safe | After any series of edits and the same number of undos, the molecule is the same as before, to the last digit |
| Scripts | Each command of the window has a test from Python. A script ended by force leaves a workspace that opens. A program without the key is refused |
| Surfaces | The surface of a known function, a hydrogen atom's density, lies where the formula puts it, within the spacing of the grid |
| Systems | Builds and tests pass on Windows, macOS and Linux. Each has been opened and used by a person before the first release |

- Logic is tested without a window, as commands on a workspace.
- Pictures are drawn without a window and compared with stored ones, with a tolerance. Where a test computer has no graphics, the test says that it was skipped.
- The everyday suite still finishes in about a minute.

## 10. Decided by the author on 2027-01-02

1. **Molecules can be built and edited** in the first version (section 3.2).
2. **Scripts can control the window** and have their own panels, as in the Java version (sections 3.8 and 3.9).
3. **PDB files come second**, before the Find language.

## 11. Risks

| Risk | Response |
|---|---|
| macOS or Linux behaves differently from the trial on Windows | Built there from the first pull request on; someone must try it there before a release |
| See-through surfaces look wrong where several overlap | Not tried yet. Tested first in pull request 8; solid surfaces are the fallback |
| A calculation does not survive the window on some system | Tested on all three in pull request 5. If it fails on one, the window there offers only to stop |
| `egui` text and accessibility fall short | Check with a screen reader and with non-Latin file names in pull request 1 |
| Previews too slow for proteins | They run beside the window and can be dropped. Measured in pull request 4 |
| A drawn molecule starts too far from a minimum for the optimizer | Tested with the molecules of the acceptance table in pull request 6. Tidying first is the remedy, a small basis set the second |
| Proteins bring cases that the table does not cover | They are named, not guessed. Charges can be corrected by hand |
| The commands for scripts must stay stable once people use them | They are marked as preliminary until the first release |
| The scope grows | Twelve pull requests, each useful alone. New wishes go after them |

## 12. Findings while building

- **Pull request 1:** the window turns 50,059 atoms at 138 to 160 frames/s in one view on the author's laptop, when the graphics card has to finish each frame, and shows its first picture within 1 s. Names in Greek and Chinese are drawn, and Windows is told the name of every control. A person with a screen reader, macOS and Linux are still to be tried. The numbers are in the [plan](../plans/2027-01-02-desktop-application.md#results).

## References

1. V. Ganesh, *J. Comput. Chem.* **30**, 661 (2009). https://doi.org/10.1002/jcc.21088
2. The Find guide of 2008, `metastudio/docs/studiodocs/FindLanguage.html` in this repository.
