# tools/tzdata

Writes `src/tzdata/zones.bin` and `src/tzdata/VERSION`. Together they are the time zones Ayu bundles (SPEC §4, "Time zones"; the compiler writes the zones a program can use into its module, and the prelude reads them there, `src/prelude/27-zone.ayu`), taken from the [IANA Time Zone Database](https://www.iana.org/time-zones). Run it from the repository's root:

```sh
cargo run -p ayu-tzdata
```

The database comes compiled to TZif (RFC 8536) by the `jiff-tzdb` crate, whose version `Cargo.lock` pins. Updating it is a version bump of `jiff-tzdb`, a run of the generator, and a review of the diff of `VERSION`. A tzdata release changes the rules of a few zones a year, so programs compiled after an update can say another offset for those zones in the future.

`cargo test -p ayu-tzdata --release` checks four things:

- `zones.bin` is what the generator writes;
- every zone reads back as it was written;
- every zone's offset, every 6 hours from 1900 to 2100 and a second either side of each change, is what [jiff](https://docs.rs/jiff) says. jiff is another reading of the same database, with its own TZif and POSIX TZ code.
- the prelude's reading of `zones.bin` (`src/prelude/27-zone.ayu`), run in an Ayu program as `Zone.offset_at`, says what jiff says too: at a second before and at each change from 1900 to 2100, and twice a year. It is the reading programs use, and past a zone's last change it works the offset out from the zone's rule.

## The form of `zones.bin`

Numbers are LEB128 varints. A signed number is zigzag-coded first: 0, -1, 1, -2 are written as 0, 1, 2, 3. "Bytes" are a varint length, then that many bytes.

```text
file   = "AYTZ" form:u8(=1) version:bytes
         names:varint { name:bytes zone:varint }   sorted by name, bytewise
         zones:varint { zone:bytes }
zone   = types:varint { offset:signed is_dst:u8 }  offsets from UTC, in seconds
         initial:varint                            the type before the first change
         changes:varint { delta:signed type:varint }
                                                   each change's moment in Unix seconds,
                                                   as the difference from the one before
                                                   (the first from 0)
         rule
rule   = 0                                         the last change's type stays
       | 1 offset:signed                           one offset, all year
       | 2 std:signed dst:signed when when         DST from the first `when` (read in
                                                   standard time) to the second (read in
                                                   daylight time)
when   = day time:signed                           time of day in seconds; may be
                                                   negative or past a day (RFC 8536 §3.3.1)
day    = 0 month:u8 week:u8 weekday:u8             Mm.w.d: weekday (0 is Sunday) of week
                                                   1 to 5 (5 the last) of the month
       | 1 n:varint                                Jn: day 1 to 365, February 29 not counted
       | 2 n:varint                                n: day 0 to 365, February 29 counted
```

Names whose data is the same, such as a link (`Asia/Calcutta` and `Asia/Kolkata`), point to one zone. A program that names one zone needs only that name's entry and that zone. The compiler can write those alone, in the same form.

Zone abbreviations (`JST`, `CST`) are not kept: one abbreviation names several zones, and Ayu does not print them. Leap seconds are not kept either. The generator refuses data that has them.

## Where the data comes from, and its terms

- **The IANA Time Zone Database** (<https://www.iana.org/time-zones>), release `2026f` as `src/tzdata/VERSION` says. It is in the public domain.
- **Compiled to TZif by the `jiff-tzdb` crate** 1.0.0 (<https://crates.io/crates/jiff-tzdb>, <https://github.com/BurntSushi/jiff>), with `zic`, from the "rearguard" data in the "slim" format. The crate is dual-licensed under the Unlicense or MIT. It is used here under the Unlicense, which releases it into the public domain.
- `zones.bin` is this generator's rewriting of that data. It is under the repository's license, as the rest of the code is.
