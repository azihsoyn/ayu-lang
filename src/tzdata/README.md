# src/tzdata

`zones.bin` holds the time zones Ayu bundles, and `VERSION` names the release of the IANA Time Zone Database they come from. Neither is written by hand. `tools/tzdata` writes both: see its README for how to make them again, their form, and where the data comes from (the IANA Time Zone Database, in the public domain, compiled to TZif by the `jiff-tzdb` crate, used under the Unlicense).
