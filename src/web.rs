//! The web target: `ayu build --target web` (SPEC §10.4).
//!
//! The module is the same as for the command line; the web build adds the
//! JavaScript runtime (`web/ayu.js`), which supplies the host imports, and a
//! page that runs `main` and shows what it prints. A browser offers fewer
//! capabilities than the command-line host, so a program that needs others is
//! rejected here, at build time, rather than failing to load.

use std::path::Path;

/// The JavaScript runtime.
pub const RUNTIME: &str = include_str!("web/ayu.js");

/// The import modules a page can supply.
const SUPPORTED: &[&str] = &["ayu:stdio", "ayu:trace"];

/// Checks that a page can run `wasm`: it imports only what the runtime
/// supplies, and has no threads.
pub fn check(wasm: &[u8]) -> Result<(), String> {
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        let Ok(wasmparser::Payload::ImportSection(reader)) = payload else {
            continue;
        };
        for import in reader.into_imports() {
            let import = import.map_err(|e| e.to_string())?;
            if SUPPORTED.contains(&import.module) {
                continue;
            }
            let why = match crate::effects::Effect::ALL
                .iter()
                .find(|e| e.import_module() == import.module)
            {
                Some(e) => format!(
                    "it uses the capability {}, which pages do not have (`ayu caps` shows which functions use it)",
                    e.name()
                ),
                None if import.module == "wasi" || import.name == "memory" => {
                    "it uses threads (`spawn` or channels), which are not supported on the web yet"
                        .to_string()
                }
                None => format!("it imports {}.{}", import.module, import.name),
            };
            return Err(format!("this program cannot run in a browser: {why}"));
        }
    }
    Ok(())
}

/// Writes a web build of `wasm` to `dir`: `<name>.wasm`, `ayu.js` and an
/// `index.html` that runs `main`.
pub fn write(dir: &Path, name: &str, wasm: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(format!("{name}.wasm")), wasm)?;
    std::fs::write(dir.join("ayu.js"), RUNTIME)?;
    std::fs::write(dir.join("index.html"), page(name))?;
    Ok(())
}

fn page(name: &str) -> String {
    let title = name.replace(['<', '>', '&', '"'], "");
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>
  body {{ font-family: ui-monospace, monospace; margin: 2rem; }}
  .failure {{ color: #b00020; }}
</style>
</head>
<body>
<pre id="out"></pre>
<script type="module">
  import {{ run }} from "./ayu.js";
  const out = document.getElementById("out");
  const show = (text, cls) => {{
    const line = document.createElement("div");
    line.textContent = text;
    if (cls) line.className = cls;
    out.append(line);
  }};
  try {{
    const result = await run("./{title}.wasm", {{ print: (text) => show(text) }});
    if (result !== undefined) show(`=> ${{result}}`);
  }} catch (e) {{
    show(`error: ${{e.message}}`, "failure");
  }}
</script>
</body>
</html>
"#
    )
}
