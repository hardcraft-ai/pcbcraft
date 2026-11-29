# The workspace, taking a project in, and branches

PCBCraft keeps every project it works on in one folder of your own, the **workspace**. Each project there is a git
repository. PCBCraft changes files inside the workspace and nowhere else: a KiCad project that lies anywhere else is
**taken in** first, as a copy, and the folder it came from is read and never written to.

```sh
pcbcraft home                         # where the workspace is, and the projects in it
pcbcraft adopt ~/old/boards/widget    # take a project in
pcbcraft place widget --fit           # from here on the name is enough
pcbcraft branch widget --new narrow   # another take on the same board
```

## Where it is

`PCBCraft` in your home folder, or the folder the environment variable `PCBCRAFT_HOME` names. The first project
taken in makes it. Do not put it in a folder that a file service copies back and forth (iCloud, Dropbox, OneDrive,
Google Drive): those break git repositories. `pcbcraft home` and the app warn when it is in one.

Three kinds of things, three places:

| What | Where | Why |
|---|---|---|
| What belongs to one board: its classes, the log of its restore points, its design rules | In the project's repository | It must travel with the board, to another machine and to helpers |
| Your settings | `settings.json` at the top of the workspace | The same for all your boards |
| What can be fetched again: answers of the part search, copies of work queues | `.cache/pcbcraft` in your home folder | Not worth keeping, never committed |

Secrets are in none of them. Keys for a part supplier come from the environment, and git signs in the way it does
for all your other repositories.

## Taking a project in

`pcbcraft adopt FOLDER` (or any file of the project: its `.kicad_pro`, `.kicad_pcb` or `.kicad_sch`) copies the
project into `WORKSPACE/NAME`, sorted:

| Folder | What goes there |
|---|---|
| `kicad/` | The KiCad project, laid out as it was: project file, schematic sheets, board, its own libraries, 3D models, and every file whose kind is not known for sure (scripts, settings of plug-ins). They may be read by their place beside the project, so they keep it |
| `doc/` | Papers and pictures: PDF, text, spreadsheets, images |
| `fab-old/` | What an earlier round of manufacturing left: plots, drill files, placement lists, archives |
| `other/` | Files from outside the project's own folder, when a larger folder was given |
| the top | `README`, `LICENSE` and the like |

Only what surely nothing reads by its place is moved out of the project's folder. Everything else stays where it was
relative to the project file, because a KiCad project is held together by relative paths.

What stays behind, each with its reason in the report: git history (it stays with the original, and the first commit
says which commit of which repository the files came from), KiCad's backups and caches, files over 50 MB
(`--max-mb`), other KiCad projects in the same folder (take each in on its own), and what the repository the folder
was in ignored, such as build output (`--with-ignored` takes that too).

`--dry-run` shows where every file would go and writes nothing. Look at it first for a large old folder.

### What is written down

`pcbcraft-origin.json` at the top of the new project records the take-in: when, from which folder, on which machine,
from which commit of which repository and whether the files were as that commit has them, and for every file where it
was, where it is now, its size and the day it was last changed. The copies keep that day as their own date. What stayed
behind is listed with the reason. The same summary is the message of the first commit.

Note what this means before you push a project somewhere public: the record holds the path of the old folder and the
name of the machine, and `doc/` holds whatever papers lay in the folder, datasheets of others included.

### What is checked

- **The netlist.** KiCad writes the netlist of the copy and of the original, and the two must be the same: every
  sheet came along and reads as before. The original is not opened by KiCad where it lies; a copy of it in its old
  layout goes to a scratch folder for that. Needs KiCad installed; without it the report says the check was not run.
- **References out of the folder.** A library or a 3D model that the project names by a path outside its own folder
  is reported and not taken. The board works without the 3D models; a library named that way must be put right by
  hand.

Not checked: that every footprint of the board is still found in a library. The board file carries its footprints
with it, so placing and routing do not need the libraries.

### A board drawn in Eagle

`pcbcraft adopt board.brd` takes an Eagle board in the same way and makes a KiCad board of it:

- The Eagle files (board, schematic, libraries, scripts) go to `eagle/` and stay as they were. Papers and old output
  are sorted as for any project.
- KiCad itself converts the board, with the reader it uses in its own window, into `kicad/NAME.kicad_pcb` with a
  project file beside it. That is the second commit; the first holds the old files alone.
- The parts' names are then placed anew on the silkscreen. Eagle boards carry their names where the libraries put
  them, small and across each other and the pads; after this they can be read. It is a restore point of its own, so
  the board exactly as KiCad converted it is one step back (`pcbcraft points`, `pcbcraft restore`). `--as-converted`
  leaves the names alone.
- The zones are poured during the conversion, as they were in Eagle: a ground pour is part of what connects such a
  board, and without it both KiCad and PCBCraft would show its ground as open.
- From a folder that holds several boards, only the files named after the one you give are taken (`lamp.brd`,
  `lamp.sch`, `lamp-rev2.pdf`); a folder with a single board is taken whole.

What is checked: the number of parts (Eagle's elements, and holes drilled straight into the board, which become
parts) and of nets on both sides, and that KiCad opens the board it wrote. One repair is made on the way: drawings
on Eagle layers that KiCad has no counterpart for come out of KiCad's reader on no layer at all, and a board saved so
KiCad refuses to open again; they are put on the layer `Eco2.User`, and the report says how many.

A file that cannot be converted is turned away with the reason, and nothing is left in the workspace: a file cut
short or not well formed, a schematic or a library under a board's name, an empty board, and files from before
Eagle 6, whose form KiCad does not read (open such a file in Eagle 6 or later and save it). KiCad gets three minutes
for one board.

What is not done: the schematic stays an Eagle schematic. KiCad converts schematics only in its own window (File,
Import, Non-KiCad Project); the board does not need it for placing and routing, since it carries its nets. The parts
keep the footprints Eagle gave them: no 3D models, and courtyards as KiCad guesses them.

### One name, one project

The project is named after its KiCad project file; `--name` gives another. A name that is taken is refused, and the
message says where the project of that name came from. The app, when you open a file from an old folder a second
time, opens the copy made the first time.

After the take-in the workspace has the truth. The old folder is an archive: nothing PCBCraft does reaches it again.

## What "never written to" covers

- A command without `-o` changes the board it is given. Outside the workspace it refuses, and says to take the
  project in.
- With `-o FILE` a command writes that file, wherever you say, and nothing else: no restore point, no repository,
  no log. That is how a single board is tried without a project (`pcbcraft place a.kicad_pcb -o b.kicad_pcb`), and it
  is the one way to write outside the workspace: by naming the file yourself.
- Restore points and branches exist only in the workspace. Outside it PCBCraft neither starts a repository nor
  commits to one it finds; a board that lies inside the repository of something else (firmware, say) is left alone
  with it.
- The app copies a project in before it opens it, after asking.

For scripts and tests that work in a scratch folder, point `PCBCRAFT_HOME` at that folder.

## Branches

A branch is another take on a board, with a history of its own: a tighter outline, the connectors on the other
side, four layers instead of two. They are plain git branches of the project's repository.

```sh
pcbcraft branch widget                # the branches, each with its last result
pcbcraft branch widget --new narrow   # start one from the board as it stands, and work on it
pcbcraft place widget --size 40x30
pcbcraft route widget
pcbcraft branch widget main           # back; narrow keeps what it had
pcbcraft branch widget --delete narrow
```

The list shows for each branch its last restore point: open connections, track length, vias, board size. That is the
comparison between takes.

Going over to another branch first commits everything in the project as it stands to the branch being left, so
coming back finds it as it was, hand edits and all. Restore points are numbered across the whole repository: a number
names one point, whichever branch it was made on.

In the app the *Branches* table is on the right. *Branch off* starts a branch from the board on the screen, saved or
not; a click on another branch opens it. Close the board in KiCad before changing branch: KiCad does not expect the
file to change under it.

(`pcbcraft explore` also speaks of branches: those are runs side by side with different parameters, of which the
best become restore points. They are not branches of the repository.)

## Where the repositories go

By default nowhere: a project is a repository on your machine. To have new projects point at a git service, give the
address once, with `{name}` where the project's name goes:

```sh
pcbcraft home --remote 'git@example.org:you/{name}.git'
```

A project taken in after that gets this address as its remote `origin`. Nothing is pushed and no repository is made
at the service: do that with the service's own tool, or let your AI assistant do it, and push when you want the
project there. The same remote serves as the work queue of `pcbcraft explore --share origin`.
