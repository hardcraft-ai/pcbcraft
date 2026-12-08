---
name: logic-header
description: Give a KiCad board headers a logic analyser plugs straight onto, with pcbcraft - one or two 2x4 pin headers with the pinout of Saleae's Logic analysers (a signal and a ground side by side), the lines worth watching chosen with the user, each pin's net and channel printed beside it on the silkscreen from the board's own data, the header left unfitted in production, and a map of headers, channels and nets written as JSON so that a capture can be set up without asking where the probes are. Use when the user asks for a debug header, a logic analyser or Saleae connector, measuring points for a scope or a multimeter, a way to watch a bus (I2C, SPI, UART) on a board, when a small board gets no test fixture, or when a schematic for a new board is being drawn and nothing on it can be measured yet.
---

# A logic analyser's header on a board

A board somebody has to bring up needs a place to measure. A bed of nails (the `jig` skill) is one; this is the
cheap one: a 2x4 pin header the analyser's cable plugs straight onto, four signals with a ground beside each. It
costs board area and nothing else, as the header is not fitted in production. A scope probe or a multimeter uses
the same header: every signal has its ground next to it.

A board should not go to be made with neither a header like this nor a fixture. Propose the headers when the
schematic is drawn, not when the board is full.

The tool is the clerk: `logic_header.py` beside this file makes the footprint and writes the map, `pcbcraft`
does the schematic and the board. Which lines are worth a pin is for you and the user to decide.

## The pinout

One port of the analyser is a 2x4 header, 2.54 mm. For a header on one's own board Saleae gives this, seen from
above (their support pages, "Logic Dimensions", the Gen 2 pinout: Logic 8, Logic Pro 8, Logic Pro 16):

| Pin | 1 | 3 | 5 | 7 | 2, 4, 6, 8 |
|---|---|---|---|---|---|
| Carries | channel 3 | channel 2 | channel 1 | channel 0 | ground |

"Channel" is counted within the port: on the port for D4-D7 pin 7 is D4 and pin 1 is D7. KiCad's symbol
`Connector_Generic:Conn_02x04_Odd_Even` has the pins numbered this way.

The connector is not keyed. Pin 1 has the square pad and is the port's top channel; turning the plug the right
way is up to whoever plugs it in, and the silkscreen says GND along the ground side to help. Saleae's own cable
for this is their 2x4 header adapter. With any other ribbon cable, check with one wire that pin 1 arrives at the
port's top channel before trusting a capture.

This has not been tried on a made board yet: the pinout is as published, the rest is as designed.

## 1. Choose the lines

Four to a header; a small board gets one or two. Ask what the person will want to see when the board does not
work, and propose from the schematic (`pcbcraft schematic FILE --json`, `pcbcraft follow BOARD REF`):

- the bus to the host or between the chips (I2C, SPI): both or all of its lines on one header, so they decode
  together;
- the debug UART's transmit line;
- what switches things: a supply enable, a wake or reset line, a chip select;
- what times a measurement: data ready, a counter's output, an interrupt.

Leave out radio lines, crystal pins and high-impedance analog nodes: the header is a stub with a probe's load on
it. Say what voltage the lines swing to; the analyser must stand it.

Put the lines of one port in the order the person will read them, the first on pin 7. Two headers side by side
are two ports side by side: D0-D3 and D4-D7.

## 2. The schematic

```sh
pcbcraft schematic add FILE Connector_Generic:Conn_02x04_Odd_Even
pcbcraft schematic connect FILE J3.7 --net HOST_SCL        # channel 0 of the port
pcbcraft schematic connect FILE J3.5 --net HOST_SDA
pcbcraft schematic connect FILE J3.3 --net DBG_TX
pcbcraft schematic connect FILE J3.1 --net PWR_EN          # channel 3
pcbcraft schematic connect FILE J3.2 J3.4 J3.6 J3.8 --net GND
pcbcraft schematic set FILE J3 --value "Logic A" --dnp yes --footprint NAME:Logic_2x04_P2.54mm_Vertical \
    --field CH7=0 --field CH5=1 --field CH3=2 --field CH1=3 --field "SALEAE=SALEAE D0-D3"
```

The fields are what the silkscreen prints: `CH1`, `CH3`, `CH5`, `CH7` are the analyser's channel on that pin (for
the second header 7, 6, 5, 4 from pin 1 down), `SALEAE` is the heading over the header. `--dnp yes` keeps the
header out of the parts to buy and to place; whoever debugs solders one in.

## 3. The footprint

The footprint is the project's own: KiCad's 2x4 header with texts added, in a library folder beside the board
(`NAME.pretty`, named in the project's `fp-lib-table`).

```sh
python3 logic_header.py footprint PROJECT/NAME.pretty/Logic_2x04_P2.54mm_Vertical.kicad_mod
```

It prints `${SHORT_NET_NAME(1)} D${CH1}` beside pin 1 and so on, `GND` along the other column and `${SALEAE}`
over the header. KiCad, and pcbcraft's views and `silk` check, put the board's own nets and fields in: `PWR_EN
D3`. Rename a net and the print follows. The courtyard is drawn round the texts, so that nothing is placed on
them; `--chars 14` leaves room for longer names (12 letters by default, the channel included).

If the project has no library of its own yet, make the folder and a `fp-lib-table` beside the board:

```
(fp_lib_table (version 7)
  (lib (name "NAME")(type "KiCad")(uri "${KIPRJMOD}/NAME.pretty")(options "")(descr "")))
```

Make the footprint before the header goes onto the board. A footprint changed in the library afterwards is not
taken to the board by `update` while its name stays the same; give the changed one a new name.

## 4. The board

```sh
pcbcraft update BOARD --apply        # the new parts come beside the board
pcbcraft fields BOARD                # their fields onto the footprints: the texts need them
pcbcraft room BOARD J3 --near U1     # where the header and its texts fit, with the move for each place
pcbcraft move BOARD J3 --to X,Y --rot DEG
pcbcraft silk BOARD                  # the texts stand clear
```

Near the sources of its lines, at an edge where a cable can reach it, its texts readable from the side the
person sits on. Two headers side by side, in the order of the ports. Look at the result (`pcbcraft render
BOARD`): the texts must say the nets, not `${…}`; a text that still shows a name in braces lacks its field.

## 5. The map

```sh
python3 logic_header.py map BOARD.kicad_pcb -o PROJECT/saleae.json
```

```json
{
  "pinout": "2x4, 2.54 mm: pins 1, 3, 5, 7 are the port's channels 3, 2, 1, 0; pins 2, 4, 6, 8 are ground",
  "levels": "3.3 V",
  "headers": {
    "J3": {"port": "SALEAE D0-D3",
           "channels": {"0": "/HOST_SCL", "1": "/HOST_SDA", "2": "/DBG_TX", "3": "/PWR_EN"},
           "decode": [{"type": "i2c", "scl": 0, "sda": 1}, {"type": "uart", "line": 2}]}
  }
}
```

It is read from the board, so it says what the board is; run it again after the nets or the headers change. It
warns of a pin joined to nothing, a ground pin that is not ground, and a channel used twice. The decoders are
guessed from the nets' names where the file has none: correct them, and add `levels` (the voltage the lines swing
to) and `notes` by hand. Those three are kept when the file is written again.

Whoever captures reads this file instead of asking where the probes are: header J3 in the port D0-D3, channel 0
is `/HOST_SCL`, I2C on channels 0 and 1. Commit it with the board.

## Then

- A note of the decision, with who made it: `pcbcraft notes BOARD --add "…" --kind decision --about J3,J4 --by WHO`.
- Tell the person what to buy once: a 2x4 pin header per port for the boards that are debugged, and the cable.
- The headers are in the schematic, so `fab` lists them as not fitted. Nothing else changes for the maker.

Saleae and Logic are trademarks of Saleae, Inc. PCBCraft is not connected with Saleae; the pinout is named so
that a board fits their analysers.
