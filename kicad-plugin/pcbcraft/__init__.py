# SPDX-License-Identifier: Apache-2.0
"""PCBCraft in KiCad's board editor: place and route the open board with the pcbcraft engine.

Each action saves the board, runs `pcbcraft` on it into a temporary file and brings the result
back into the open board, so Undo and the rest of the editor keep working as usual.
"""

import os
import shutil
import subprocess
import tempfile

import pcbnew


def engine():
    """Path of the pcbcraft command: PCBCRAFT in the environment, the PATH, or the usual places."""
    tries = [os.environ.get("PCBCRAFT"), shutil.which("pcbcraft")]
    home = os.path.expanduser("~")
    tries += [os.path.join(home, ".cargo", "bin", "pcbcraft"), os.path.join(home, ".local", "bin", "pcbcraft"), "/usr/local/bin/pcbcraft"]
    for t in tries:
        if t and os.path.isfile(t):
            return t
    raise RuntimeError("The pcbcraft command was not found. Put it on the PATH or set PCBCRAFT to its path.")


def run_engine(stage, board_file, extra=()):
    """Run a stage into a temporary board file; returns (result file, what the engine printed)."""
    out = os.path.join(tempfile.mkdtemp(prefix="pcbcraft-"), os.path.basename(board_file))
    # The design rules live in the project file next to the board.
    pro = os.path.splitext(board_file)[0] + ".kicad_pro"
    if os.path.isfile(pro):
        shutil.copy(pro, os.path.splitext(out)[0] + ".kicad_pro")
    r = subprocess.run([engine(), stage, board_file, "-o", out, "--quiet", *extra], capture_output=True, text=True)
    if not os.path.isfile(out):
        raise RuntimeError(r.stdout + r.stderr)
    return out, r.stdout


# Items taken off the board stay referenced here. KiCad's Python layer loses its type
# information when a removed item is garbage collected, and every later call then fails.
_removed = []


def remove_tracks(board):
    """Take the unlocked tracks and vias off the board."""
    gone = [t for t in board.GetTracks() if not t.IsLocked()]
    for t in gone:
        board.Remove(t)
    _removed.extend(gone)
    return len(gone)


def apply_placement(board, result):
    """Move the board's footprints to where they are in the result."""
    by_ref = {f.GetReference(): f for f in result.GetFootprints()}
    moved = 0
    for f in board.GetFootprints():
        src = by_ref.get(f.GetReference())
        if src is None or f.IsLocked():
            continue
        if f.GetPosition() != src.GetPosition() or f.GetOrientation() != src.GetOrientation():
            f.SetPosition(src.GetPosition())
            f.SetOrientation(src.GetOrientation())
            moved += 1
    return moved


def apply_routing(board, result):
    """Replace the board's unlocked tracks and vias with those of the result."""
    remove_tracks(board)
    added = 0
    for t in result.GetTracks():
        c = t.Duplicate()
        net = board.FindNet(t.GetNetname())
        if net is not None:
            c.SetNet(net)
        board.Add(c)
        added += 1
    return added


def run_stage(board, stage, extra=()):
    board_file = board.GetFileName()
    if not board_file:
        raise RuntimeError("Save the board first.")
    pcbnew.SaveBoard(board_file, board)
    out, text = run_engine(stage, board_file, extra)
    result = pcbnew.LoadBoard(out)
    if stage == "place":
        # Tracks no longer fit the moved parts.
        remove_tracks(board)
        n = apply_placement(board, result)
        summary = "%d parts moved" % n
    else:
        n = apply_routing(board, result)
        summary = "%d tracks and vias" % n
    shutil.rmtree(os.path.dirname(out), ignore_errors=True)
    lines = [l for l in text.splitlines() if l.startswith(("place", "route", "check", "copper", "  failed", "  warning"))]
    return summary + "\n\n" + "\n".join(lines)


class Action(pcbnew.ActionPlugin):
    stage = ""
    title = ""
    about = ""

    def defaults(self):
        self.name = self.title
        self.category = "PCBCraft"
        self.description = self.about
        self.show_toolbar_button = True

    def Run(self):
        import wx

        try:
            msg = run_stage(pcbnew.GetBoard(), self.stage)
            pcbnew.Refresh()
            wx.MessageBox(msg, self.title)
        except Exception as e:  # shown to the user instead of a silent failure
            wx.MessageBox(str(e), self.title, wx.ICON_ERROR)


class Place(Action):
    stage = "place"
    title = "PCBCraft: place parts"
    about = "Place the unlocked parts automatically inside the board outline"


class Route(Action):
    stage = "route"
    title = "PCBCraft: route board"
    about = "Route the board: unlocked tracks are replaced"


def in_editor():
    """True inside KiCad's board editor; false when the module is loaded by a script or a test."""
    try:
        import wx

        return wx.GetApp() is not None
    except Exception:
        return False


if in_editor():
    Place().register()
    Route().register()
