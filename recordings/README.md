# Recorded runs

Each directory holds a program (`main.ayu`), the made-up data it reads, and a
run of it recorded with `ayu run main.ayu --record=run.ayurec`. On a change to
the standard packages, the change certificate replays each recording on the
program as the change leaves it (`ayu replay run.ayurec --against main.ayu`,
SPEC §12.8, "Regression replay"): the same outcome as recorded, or where it
differs. A recording keeps the module it was made with, so it is the "before".

**Test data only.** This repository is public, and a recording holds what its
run was given. `tools/recordings/check.py`, run by CI, refuses a recording
that answers anything but reading files committed beside it (byte for byte),
the clock and `random.bits`: no environment, network, database or program
arguments. Never put a recording of a real run here.

To record them again (after changing a program or its data, or when a change
of behavior is meant): `AYU=/absolute/path/to/ayu tools/recordings/record.sh`.
