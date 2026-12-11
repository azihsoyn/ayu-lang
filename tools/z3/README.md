# tools/z3

The version of [Z3](https://github.com/Z3Prover/z3) that Ayu's proofs are made with: `VERSION`.

What a solver proves within its time limit depends on its version. A goal one version proves in a second, another may give up on; `std/hash:words`'s overflow goals are proved by Z3 5.4 and not by 4.13. So each standard package's `ayu.proofs` (`src/std/<name>/ayu.proofs`), whose checks every build leaves out, is made with this version alone:

- its `solver` says the version that made it, and `cargo test --test std_proofs` checks that it is this one;
- `AYU_BLESS=1 cargo test --test std_proofs -- --ignored` refuses to write them with another, and CI (`.github/workflows/proofs.yml`) writes them with this one after each change on main;
- CI installs this version, so that `tests/verify/`'s findings are the ones written here.

A proof stays valid whichever version found it. What the pin keeps is that anyone can make the same files again.

## Installing it

```sh
export AYU_SMT="$(tools/z3/install.sh)/z3"
```

`install.sh` downloads Z3's own release for the machine (macOS on arm64 or x86-64, Linux on x86-64), checks its SHA-256 against the one written in the script, and installs it in `~/.cache/ayu/z3-<version>` (or the directory given). It prints the directory of the `z3` command. A distribution's package (`apt install z3`, Homebrew) is whatever version it has, and may prove other goals.

## Moving to another version

1. Change `VERSION`, and the assets' names and SHA-256 in `install.sh` (GitHub's release page lists each asset's digest). The Linux build must run on CI's runner: 5.4.2 and later need glibc 2.43, newer than Ubuntu 24.04's 2.39.
2. Write the files again with the new version: `AYU_BLESS=fresh cargo test --test std_proofs -- --ignored`.
3. Rewrite `tests/verify/`'s findings: `AYU_BLESS=1 cargo test --test verify`.
4. Review both diffs: a proof that is lost is a check that builds keep again.
