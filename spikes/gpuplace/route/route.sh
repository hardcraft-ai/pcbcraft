#!/bin/bash
# Freerouting (freerouting-cli, macOS arm64 ~/.local/opt/freerouting/cli) and pcbcraft route on the same
# emptied board (tracks and vias taken up, zones kept), both measured alike: KiCad DRC, length, vias.
# route.sh DIR: jokainen DIR/*.kicad_pcb kummallakin reitittimellä, tulokset DIR/route/
PY=/Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/Current/bin/python3
KC=/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli
FR=~/.local/opt/freerouting/cli/freerouting-cli
H=$(cd "$(dirname "$0")" && pwd)
D=$1; R=$D/route; mkdir -p $R
odota() { while [ "$(sysctl -n vm.loadavg | awk '{printf "%d", $2}')" -ge 5 ]; do sleep 30; done; }
drc() { $KC pcb drc --refill-zones --format json -o $1.drc.json $1 >/dev/null 2>&1; python3 -c "
import json; d=json.load(open('$1.drc.json'))
v=[x for x in d.get('violations',[]) if x.get('severity')=='error']
print('unconnected %d errors %d' % (len(d.get('unconnected_items',[])), len(v)))"; }
for f in $D/*.kicad_pcb; do
  n=$(basename $f .kicad_pcb)
  $PY $H/kc.py strip $f $R/$n-empty.kicad_pcb $R/$n.dsn 2>/dev/null >/dev/null
  odota
  t=$(date +%s)
  taskpolicy -b $FR -de $R/$n.dsn -do $R/$n.ses -mp ${PASSES:-100} -mt 4 > $R/$n-fr.log 2>&1
  tf=$(( $(date +%s) - t ))
  $PY $H/kc.py ses $R/$n-empty.kicad_pcb $R/$n.ses $R/$n-fr.kicad_pcb 2>/dev/null >/dev/null
  odota
  t=$(date +%s)
  taskpolicy -b pcbcraft route $R/$n-empty.kicad_pcb -o $R/$n-pc.kicad_pcb > $R/$n-pc.log 2>&1
  tp=$(( $(date +%s) - t ))
  echo "$n freerouting ${tf}s $($PY $H/kc.py measure $R/$n-fr.kicad_pcb 2>/dev/null) $(drc $R/$n-fr.kicad_pcb)"
  echo "$n pcbcraft    ${tp}s $($PY $H/kc.py measure $R/$n-pc.kicad_pcb 2>/dev/null) $(drc $R/$n-pc.kicad_pcb)"
done
