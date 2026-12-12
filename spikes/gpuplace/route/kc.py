# KiCadin Pythonilla: strip IN OUT DSN | ses BOARD SES OUT | measure BOARD
import sys, pcbnew
cmd = sys.argv[1]
if cmd == 'strip':
    b = pcbnew.LoadBoard(sys.argv[2])
    for t in list(b.GetTracks()):
        b.Remove(t)
    pcbnew.SaveBoard(sys.argv[3], b)
    b = pcbnew.LoadBoard(sys.argv[3])
    print('dsn', pcbnew.ExportSpecctraDSN(b, sys.argv[4]))
elif cmd == 'ses':
    b = pcbnew.LoadBoard(sys.argv[2])
    print('ses', pcbnew.ImportSpecctraSES(b, sys.argv[3]))
    pcbnew.SaveBoard(sys.argv[4], b)
elif cmd == 'measure':
    b = pcbnew.LoadBoard(sys.argv[2])
    length = 0.0; vias = 0
    for t in b.GetTracks():
        if t.GetClass() == 'PCB_VIA':
            vias += 1
        else:
            length += t.GetLength() / 1e6
    print('length %.1f vias %d' % (length, vias))
