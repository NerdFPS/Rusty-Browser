//! Same pipeline as the window, into a memory buffer: for measuring and for
//! machines without a display.

use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context as _};
use paint::paint::FontRasterizer;
use session::{Input, Output, Session};

use crate::bar::{self, AddressBar, TabLabel};
use crate::loader::{AppEvent, Images};
use crate::stats::Telemetry;
use crate::view::View;

pub struct Options {
    pub address: String,
    pub size: (u32, u32),
    pub screenshot: Option<String>,
    pub console: bool,
    /// Longest wait for a page that never comes to rest.
    pub wait: Duration,
    /// Code to run once the page is at rest.
    pub eval: Option<String>,
}

/// The page is done when it has nothing new to say for so long.
const REST: Duration = Duration::from_millis(400);

pub fn run(o: &Options) -> anyhow::Result<()> {
    let rasterizer = FontRasterizer::shared().ok_or_else(|| anyhow!("nenhuma fonte encontrada"))?;
    paint::image::set_deferred(true);
    let started = Instant::now();
    let (tx, rx) = channel();
    let from_tab = tx.clone();
    let page = (
        o.size.0,
        o.size.1.saturating_sub(bar::HEIGHT.unsigned_abs()).max(1),
    );
    let session = Session::start(page, move |out| {
        let _ = from_tab.send(AppEvent::Tab(0, out));
    })?;
    let images = Images::start(move |event| {
        let _ = tx.send(event);
    })?;
    session.send(Input::Navigate(o.address.clone()));

    let mut view = View::new(o.size.0, o.size.1, bar::HEIGHT);
    let mut address_bar = AddressBar::default();
    let mut telemetry = Telemetry::new(true);
    let mut buf = vec![0u32; o.size.0 as usize * o.size.1 as usize];
    let mut frame = |view: &mut View, buf: &mut [u32], previous: bool| {
        let t = Instant::now();
        if view.render(buf, previous, rasterizer).is_some() {
            telemetry.frame(t.elapsed(), view.damage_stats(), rasterizer);
        }
    };
    let (mut loading, mut fresh, mut pending) = (true, true, 0);
    let (mut first, mut done) = (None, None);
    let mut painted = false;
    let mut eval = o.eval.as_ref();
    // Scripts may be busy when nothing else happens: then nobody answers.
    let (mut asked, mut quiet) = (false, false);
    while started.elapsed() < o.wait {
        let event = match rx.recv_timeout(REST) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) if loading || asked || pending > 0 => continue,
            Err(RecvTimeoutError::Timeout) => {
                quiet = eval.is_none();
                asked = true;
                session.send(Input::Run(eval.take().cloned().unwrap_or_default()));
                continue;
            }
            Err(_) => break,
        };
        if matches!(event, AppEvent::Tab(_, Output::Ran)) {
            asked = false;
            if quiet {
                break;
            }
            continue;
        }
        quiet = false;
        match event {
            AppEvent::Tab(_, Output::Frame(page)) => {
                first.get_or_insert_with(|| started.elapsed());
                view.set_page(*page, !std::mem::take(&mut fresh));
                frame(&mut view, &mut buf, painted);
                painted = true;
            }
            AppEvent::Tab(_, Output::NewPage) => fresh = true,
            AppEvent::Tab(_, Output::Loading(on)) => {
                loading = on;
                if !on {
                    done = Some(started.elapsed());
                }
            }
            AppEvent::Tab(_, Output::Url(url)) => address_bar.show(&url),
            AppEvent::Tab(_, Output::ScrollTo(y)) => view.scroll_to(y as i32),
            AppEvent::Tab(_, Output::Console(line)) if o.console => eprintln!("[console] {line}"),
            AppEvent::Tab(..) => {}
            AppEvent::Image(key) => {
                pending -= 1;
                let relayout = paint::image::take_size_wanted(key);
                view.image_loaded(key);
                session.send(Input::ImageReady { relayout });
                if painted {
                    frame(&mut view, &mut buf, true);
                }
            }
        }
        pending += images.request();
    }
    let ms = |t: Option<Duration>| t.map_or(-1.0, |t| t.as_secs_f64() * 1000.0);
    eprintln!(
        "[headless] {} | {} | altura {} px | primeiro quadro {:.0} ms, carregada {:.0} ms",
        address_bar.text,
        view.title().unwrap_or("(sem título)"),
        view.content_height(),
        ms(first),
        ms(done),
    );
    let label = TabLabel {
        title: view.title().unwrap_or("").to_string(),
        loading,
    };
    view.set_bar(address_bar.commands(o.size.0, &[label], 0));
    frame(&mut view, &mut buf, painted);
    if let Some(path) = &o.screenshot {
        let rgba: Vec<u8> = buf
            .iter()
            .flat_map(|p| {
                let [_, r, g, b] = p.to_be_bytes();
                [r, g, b, 255]
            })
            .collect();
        let png = paint::png::encode(o.size.0, o.size.1, &rgba);
        std::fs::write(path, png).with_context(|| format!("não foi possível gravar {path}"))?;
    }

    loop {
        let before = view.scroll();
        view.scroll_by(48);
        if view.scroll() == before {
            break;
        }
        frame(&mut view, &mut buf, true);
    }
    telemetry.print(view.damage_stats(), rasterizer);
    Ok(())
}
