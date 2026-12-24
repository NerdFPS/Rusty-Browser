//! Lightweight browser window. See `--help`.

mod bar;
mod headless;
mod loader;
mod stats;
mod view;
mod window;

use std::time::Duration;

use anyhow::{bail, Context as _};

const HELP: &str = "\
Uso: rusty-browser-lite [opções] [URL, arquivo.html ou busca]

  --stats               mostra telemetria (RAM dos caches, despejos, repintura parcial, tempo)
  --size LxA            tamanho da janela (padrão 1024x768)
  --image-cache-mb N    teto do cache de imagens (padrão 64)
  --glyph-cache-mb N    teto do cache de letras (padrão 8)
  --net-cache-mb N      teto do cache de rede (padrão 32)
  --headless            sem janela: carrega, rola a página inteira e mostra a telemetria
  --screenshot ARQ.png  com --headless, salva a página carregada
  --wait N              com --headless, espera no máximo N segundos (padrão 20)
  --eval CÓDIGO         com --headless, executa JavaScript na página já carregada
  --console             mostra o console das páginas

Teclas: Ctrl+L endereço, Ctrl+F busca na página (Enter: próximo, Shift+Enter: anterior),
Ctrl+T/Ctrl+W abre/fecha aba, Ctrl+Tab e Ctrl+1..9 trocam de aba, F5 recarrega,
Alt+Esquerda/Direita volta/avança, Ctrl+C copia o texto selecionado, setas/PgUp/PgDn/Home/End rolam.";

struct Args {
    address: String,
    size: (u32, u32),
    stats: bool,
    headless: bool,
    screenshot: Option<String>,
    console: bool,
    wait: Duration,
    eval: Option<String>,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> anyhow::Result<Option<Args>> {
    let mut out = Args {
        address: "about:blank".into(),
        size: (1024, 768),
        stats: false,
        headless: false,
        screenshot: None,
        console: false,
        wait: Duration::from_secs(20),
        eval: None,
    };
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .with_context(|| format!("{arg} precisa de um valor"))
        };
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--stats" => out.stats = true,
            "--headless" => out.headless = true,
            "--console" => out.console = true,
            "--eval" => out.eval = Some(value()?),
            "--wait" => {
                let v = value()?;
                let seconds = v.parse().with_context(|| format!("número inválido: {v}"))?;
                out.wait = Duration::from_secs(seconds);
            }
            "--screenshot" => out.screenshot = Some(value()?),
            "--size" => {
                let v = value()?;
                out.size = v
                    .split_once('x')
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                    .filter(|(w, h)| (100..=8192).contains(w) && (100..=8192).contains(h))
                    .with_context(|| format!("tamanho inválido: {v}"))?;
            }
            "--image-cache-mb" => paint::image::set_image_cache_budget(mebibytes(&value()?)?),
            "--net-cache-mb" => net::cache::set_budget(mebibytes(&value()?)?),
            "--glyph-cache-mb" => {
                let bytes = mebibytes(&value()?)?;
                paint::paint::FontRasterizer::shared()
                    .context("nenhuma fonte encontrada")?
                    .set_glyph_cache_budget(bytes);
            }
            _ if arg.starts_with("--") => bail!("opção desconhecida: {arg}"),
            _ => out.address = loader::normalize_address(&arg),
        }
    }
    Ok(Some(out))
}

fn mebibytes(value: &str) -> anyhow::Result<usize> {
    value
        .parse::<usize>()
        .ok()
        .and_then(|mb| mb.checked_mul(1024 * 1024))
        .with_context(|| format!("número inválido: {value}"))
}

fn main() -> anyhow::Result<()> {
    let Some(args) = parse_args(std::env::args().skip(1))? else {
        println!("{HELP}");
        return Ok(());
    };
    if args.headless {
        headless::run(&headless::Options {
            address: args.address,
            size: args.size,
            screenshot: args.screenshot,
            console: args.console,
            wait: args.wait,
            eval: args.eval,
        })
    } else {
        window::run(args.address, args.size, args.stats, args.console)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> anyhow::Result<Option<Args>> {
        parse_args(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn arguments() {
        let a = parse(&["--stats", "--size", "800x600", "http://x/"])
            .unwrap()
            .unwrap();
        assert!(a.stats && a.size == (800, 600) && a.address == "http://x/");
        assert_eq!(parse(&[]).unwrap().unwrap().address, "about:blank");
        assert!(parse(&["--help"]).unwrap().is_none());
        assert!(parse(&["--size", "9x9", "http://x/"]).is_err());
        assert!(parse(&["--nope"]).is_err());
    }
}
