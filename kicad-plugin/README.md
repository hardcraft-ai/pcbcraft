# PCBCraft actions for KiCad

Two actions for KiCad's board editor, under *Tools → External Plugins*:

- **PCBCraft: place parts** places the unlocked parts inside the board outline. Tracks are removed, because they no
  longer fit.
- **PCBCraft: route board** routes the board. Locked tracks stay, the rest are replaced.

Both save the board, run the `pcbcraft` command on it and bring the result into the open board. Undo works as usual.

## Install

1. Build or download the `pcbcraft` command and put it on your PATH (or set the `PCBCRAFT` environment variable to
   its full path).
2. Copy the `pcbcraft` folder from this directory into KiCad's plugin folder. *Tools → External Plugins → Open Plugin
   Directory* opens it.
3. *Tools → External Plugins → Refresh Plugins*.

## Status

AI draft. The code that brings a result into a board is tested from KiCad 9's Python outside the editor; the toolbar
actions themselves have not yet been tried inside the editor.
