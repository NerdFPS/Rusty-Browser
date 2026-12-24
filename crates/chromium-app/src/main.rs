//! Rusty Browser: Chromium shows the pages; everything around them is here,
//! and it is made to use little memory and processor.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod address;
mod app;
mod bar;
mod engine;
mod field;
mod frame;
mod keys;
mod pages;
mod rest;
mod shield;
mod store;

use std::path::PathBuf;

const HELP: &str = "\
Uso: rusty-browser [opções] [endereços ou buscas]
  --data PASTA   onde guardar favoritos, histórico, cookies e cache
  -h, --help     mostra esta ajuda";

pub struct Args {
    data: Option<PathBuf>,
    addresses: Vec<String>,
}

fn parse(mut args: impl Iterator<Item = String>) -> anyhow::Result<Option<Args>> {
    let mut out = Args {
        data: None,
        addresses: Vec::new(),
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--data" => match args.next() {
                Some(dir) => out.data = Some(std::path::absolute(dir)?),
                None => anyhow::bail!("falta a pasta depois de --data"),
            },
            a if a.starts_with("--") => anyhow::bail!("opção desconhecida: {a}"),
            a => out.addresses.push(address::normalize(a)),
        }
    }
    Ok(Some(out))
}

fn main() -> anyhow::Result<()> {
    match parse(std::env::args().skip(1))? {
        Some(args) => app::run(args),
        None => {
            println!("{HELP}");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn arguments() {
        let parse = |a: &[&str]| super::parse(a.iter().map(|s| s.to_string()));
        let a = parse(&["--data", "x", "a.com"]).unwrap().unwrap();
        assert!(a.data.unwrap().is_absolute());
        assert_eq!(a.addresses, ["https://a.com"]);
        assert!(parse(&["-h"]).unwrap().is_none());
        assert!(parse(&["--nope"]).is_err() && parse(&["--data"]).is_err());
    }
}
