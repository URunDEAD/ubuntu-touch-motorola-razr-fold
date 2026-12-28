# Slots and the seven starts

The phone has two sets of start partitions, slot a and slot b. The bootloader keeps flags for each in the partition table: attempts left (0 to 7),
successful, unbootable. **A slot that is not marked successful loses one attempt at each normal start.** Android marks it after a good
start. Writing `boot_b` with fastboot, as `start-by-itself` does, clears the mark, so Ubuntu Touch has to set it again, or the phone stops in the
bootloader after seven starts.

| Situation | What the bootloader does |
|---|---|
| Normal start, marked | Starts, counts nothing |
| Normal start, not marked | Takes one attempt, starts |
| Normal start, not marked, no attempts left | Puts the slot out of use and stays in the bootloader, if slot a is out of use too |
| Start from the computer (`fastboot boot`), charging | Counts nothing |
| `fastboot flash boot_b` | Clears the mark and gives seven attempts, but only if the slot was marked or out of use |

This was read in the code of the phone's own bootloader (`MBM-3.0-blanc_g`, 260804).

## How the mark comes back

1. `blanc-healthy.service` waits until the same compositor and the shell have run for five minutes. Then it saves the partition tables of all disks in
   `/userdata/.blanc-slot` and leaves the note `/userdata/.blanc-healthy`, with the number of attempts left and a checksum of `boot_b`. If the storage cannot be written, there is no note.
2. At the next start, `blanc-init` finds the note, before it unlocks `userdata`. It saves the tables once more and calls [`blanc-slot`](../rootfs/slot).
   That is the only moment when an installed system has every disk write-protected and nothing in use, which the program asks for.
3. `blanc-slot` lifts the write protection of slot b's disk, sets the one bit in both copies of the table, reads them back, and closes the disk again.
   The backup copy comes first, so there is a whole copy at every moment.

- Not in a start from the computer: only the file for the partition has `blanc.from=boot` on its command line, and one attempt must have been
  taken since the note. Not twice: a marked slot is left alone. Not on slot a: the program knows only `boot_b`.
- If anything is not as expected, nothing is written, the reason is kept, and the start goes on. Each good start gives one more try.
- Another start file written since the note has to prove itself first: its checksum differs, and the note goes.
- Of seven attempts at least three are needed: one for the good start, one for the next, and one that must still be left when the bit is set. With
  fewer the mark comes too late, and the phone stops in the bootloader as described below.
- A start file from before this was built in has no `blanc.from=boot`. Its starts count and never lead to the mark. After an update of only the system
  image, run `start-by-itself` of the new installer too.
- A copy of the partition's file started with `fastboot boot` looks like a normal start while it runs. It can leave a note, but the mark itself always needs a
  normal start after it.
- `start-by-itself` refuses on a phone that runs slot a, or whose slot a is not out of use. `blanc-slot` would refuse there, and without the mark
  the bootloader would go over to slot a, which can hold older software.

## Looking at it

On the phone: `sudo /usr/libexec/blanc/blanc-boot slot`. What the marking said: `sudo cat /userdata/.blanc-slot/result.txt`. In the bootloader:
`fastboot getvar all` shows `slot-successful:_b`, `slot-retry-count:_b` and `slot-unbootable:_b`.

**If the phone stays in the bootloader** because no attempt was left, run `start-by-itself` again. It should give seven new ones. That
was read in the bootloader's code, not tried.

**If it says that a copy of the table could not be written**, one copy is still whole. By its code the bootloader uses that one and writes the other
new from it. `sudo /usr/libexec/blanc/blanc-slot check` shows which copy is broken. `blanc-slot undo` puts a saved table back, but refuses while a
partition of that disk is mounted, so it works in the diagnostic shell and not in the running system.

`tools/test-in-vm` runs all of this with made-up disks, `rootfs/slot/tests/independent` tests the program alone. On the
phone (28 December 2026) writing `boot_b` gave seven attempts, a normal start took one, a start from the computer none. The second normal start set the mark,
and the third took nothing more.
