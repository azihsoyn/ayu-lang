//! Writes `src/tzdata/zones.bin` and `src/tzdata/VERSION` from the IANA
//! Time Zone Database that `jiff-tzdb` carries. Run from the repository's
//! root: `cargo run -p ayu-tzdata`.
//!
//! The data is the IANA Time Zone Database (public domain), compiled to TZif
//! by the `jiff-tzdb` crate (Unlicense or MIT, used under the Unlicense):
//! see lib.rs and README.md.

fn main() {
    let data = match ayu_tzdata::generate() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("ayu-tzdata: {e}");
            std::process::exit(1);
        }
    };
    std::fs::create_dir_all("src/tzdata").expect("src/tzdata");
    std::fs::write("src/tzdata/zones.bin", &data).expect("zones.bin");
    std::fs::write("src/tzdata/VERSION", format!("{}\n", ayu_tzdata::version())).expect("VERSION");
    println!(
        "src/tzdata/zones.bin: {} bytes, tzdata {}",
        data.len(),
        ayu_tzdata::version()
    );
}
