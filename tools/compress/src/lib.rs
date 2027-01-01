//! A file as brotli and as gzip, each at its strongest: a page's files are
//! compressed once, when it is built, and sent many times.

use std::io::{Result, Write};

/// `whole` as brotli. The window holds the whole of a large module (2^24
/// bytes, the most a browser takes), so that what repeats across it is found.
pub fn brotli(whole: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let params = brotli::enc::BrotliEncoderParams {
        quality: 11,
        lgwin: 24,
        size_hint: whole.len(),
        ..Default::default()
    };
    brotli::BrotliCompress(&mut &whole[..], &mut out, &params)?;
    Ok(out)
}

/// `whole` as gzip, with no time and no name in it: the same file gives the
/// same bytes.
pub fn gzip(whole: &[u8]) -> Result<Vec<u8>> {
    let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    out.write_all(whole)?;
    out.finish()
}
