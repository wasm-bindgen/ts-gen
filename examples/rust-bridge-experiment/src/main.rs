use std::path::PathBuf;

use anyhow::{bail, Context};

const USAGE: &str = "usage: rust-bridge-experiment <input.tw> [-o <out.rs>] [--with <lib.tw>]...";

fn read(path: &PathBuf) -> anyhow::Result<ts_gen_abi::ir::Ir> {
    let src = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
    ts_gen_abi::text::parse(&src).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let (mut input, mut output, mut libs) = (None, None, Vec::new());
    while let Some(a) = args.next() {
        match a.as_str() {
            "-o" | "--output" => output = args.next().map(PathBuf::from),
            "--with" => match args.next() {
                Some(lib) => libs.push(PathBuf::from(lib)),
                None => bail!("--with takes <lib.tw>"),
            },
            "-h" | "--help" => {
                println!("{USAGE}\nprofile: {}", rust_bridge_experiment::PROFILE);
                return Ok(());
            }
            _ if input.is_none() => input = Some(PathBuf::from(a)),
            _ => bail!("unexpected argument `{a}`"),
        }
    }
    let Some(input) = input else { bail!("{USAGE}") };
    let ir = read(&input)?;
    let libs: Vec<_> = libs.iter().map(read).collect::<Result<_, _>>()?;
    let out = rust_bridge_experiment::generate(&ir, &libs.iter().collect::<Vec<_>>());
    for s in &out.skipped {
        eprintln!("skipped {}: {}", s.key, s.reason);
    }
    match output {
        Some(p) => std::fs::write(&p, out.rust).with_context(|| p.display().to_string())?,
        None => print!("{}", out.rust),
    }
    Ok(())
}
