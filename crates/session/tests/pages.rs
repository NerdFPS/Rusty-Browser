//! Whole pages, from a server on this computer, in a tab without a window.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lite_engine::{paint::paint::PaintCommand, RenderedPage};
use session::{Input, KeyPress, Mods, Mouse, Output, Session};

/// Serves these paths; `?` and what follows is ignored. Remembers requests.
struct Server {
    base: String,
    seen: Arc<Mutex<Vec<String>>>,
}

type Pages = &'static [(&'static str, &'static str, &'static str)];

fn serve(pages: Pages) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    std::thread::spawn(move || {
        let pages: HashMap<_, _> = pages.iter().map(|(p, h, b)| (*p, (*h, *b))).collect();
        for stream in listener.incoming() {
            let (pages, log) = (pages.clone(), Arc::clone(&log));
            std::thread::spawn(move || {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut head, mut length) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                    head += &line;
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let path = head.split(' ').nth(1).unwrap().split('?').next().unwrap();
                if path == "/slow.js" {
                    std::thread::sleep(Duration::from_millis(300));
                }
                let (headers, text) = pages.get(path).unwrap_or(&("404", "nada"));
                let status = if *headers == "404" {
                    "404 No"
                } else {
                    "200 OK"
                };
                let headers = headers.trim_start_matches("404");
                let kind = if headers.to_lowercase().contains("content-type") {
                    ""
                } else {
                    "Content-Type: text/html\r\n"
                };
                log.lock()
                    .unwrap()
                    .push(head.clone() + "\n" + &String::from_utf8_lossy(&body));
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\n{kind}{headers}Content-Length: {}\r\n\
                     Connection: close\r\n\r\n{text}",
                    text.len()
                );
            });
        }
    });
    Server { base, seen }
}

struct Tab {
    session: Session,
    out: Receiver<Output>,
    frame: RenderedPage,
    url: String,
    log: Vec<String>,
    others: Vec<Output>,
}

impl Tab {
    fn open(url: &str) -> Self {
        let (tx, out) = channel();
        let session = Session::start((800, 600), move |o| {
            let _ = tx.send(o);
        })
        .unwrap();
        session.send(Input::Navigate(url.to_string()));
        Self {
            session,
            out,
            frame: RenderedPage::default(),
            url: String::new(),
            log: Vec::new(),
            others: Vec::new(),
        }
    }

    fn text(&self) -> String {
        let commands = self.frame.commands.iter().chain(&self.frame.fixed.commands);
        let texts = commands.filter_map(|c| match c {
            PaintCommand::Text { text, .. } => Some(text.as_str()),
            _ => None,
        });
        let all = texts.collect::<Vec<_>>().join(" ");
        all.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Wait until something is so.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(8);
        while !done(self) {
            let left = end.saturating_duration_since(Instant::now());
            match self.out.recv_timeout(left) {
                Ok(Output::Frame(f)) => self.frame = *f,
                Ok(Output::Url(u)) => self.url = u,
                Ok(Output::Console(l)) => self.log.push(l),
                Ok(o) => self.others.push(o),
                Err(_) => panic!(
                    "{what}\nurl: {}\ntexto: {}\nconsole: {:#?}",
                    self.url,
                    self.text(),
                    self.log
                ),
            }
        }
    }

    fn until_text(&mut self, text: &str) {
        self.until(text, |t| t.text().contains(text));
    }

    /// Where the element of a text is, and its number.
    fn find(&self, text: &str) -> (u32, f32, f32) {
        let all = [&self.frame.commands, &self.frame.fixed.commands];
        let hits = [&self.frame.hits, &self.frame.fixed.hits];
        for (commands, hits) in all.into_iter().zip(hits).rev() {
            let place = commands.iter().find_map(|c| match c {
                PaintCommand::Text { x, y, text: t, .. } if t.contains(text) => {
                    Some((x + 2.0, y + 5.0))
                }
                _ => None,
            });
            if let Some((x, y)) = place {
                let hit = hits.iter().rev().find(|h| h.rect.contains(x, y)).unwrap();
                return (hit.uid, x, y);
            }
        }
        panic!("{text} não está em: {}", self.text());
    }

    fn click_at(&self, uid: u32, x: f32, y: f32) {
        for what in [Mouse::Move, Mouse::Down, Mouse::Up] {
            self.session.send(Input::Mouse {
                what,
                uid: Some(uid),
                x,
                y,
                button: 0,
                clicks: 1,
                mods: Mods::default(),
            });
        }
    }

    fn click(&self, text: &str) {
        let (uid, x, y) = self.find(text);
        self.click_at(uid, x, y);
    }

    fn press(&self, key: &str) {
        for down in [true, false] {
            self.session.send(Input::Key(KeyPress {
                key: key.into(),
                code: String::new(),
                text: match key {
                    "Enter" => Some("\r".into()),
                    k if k.chars().count() == 1 => Some(k.into()),
                    _ => None,
                },
                mods: Mods::default(),
                down,
                repeat: false,
            }));
        }
    }
}

#[test]
fn scripts_change_the_page() {
    let s = serve(&[
        (
            "/",
            "",
            "<title>A</title><body><p id=p>antes</p><script>
             document.write('<b>escrito</b>');
             const p = document.getElementById('p');
             p.textContent = 'agora ' + p.parentNode.tagName;
             p.classList.add('x'); p.style.color = 'red'; p.dataset.fooBar = '1';
             const ul = document.createElement('ul');
             ul.innerHTML = '<li>um</li><li>dois</li>';
             document.body.append(ul);
             document.addEventListener('DOMContentLoaded', () => {
               ul.insertAdjacentHTML('beforeend', '<li>' + [
                 document.querySelectorAll('ul > li').length, p.outerHTML.includes('data-foo-bar'),
                 getComputedStyle(p).color, p.matches('.x'), ul.children[1].textContent,
                 externo, typeof modulo].join('/') + '</li>');
             });
             window.onload = () => { document.title = 'pronto'; ul.append('fim ' + modulo + self.asy); };
             </script><script src=/a.js></script><script async src=/b.js></script>
             <script type=module>import { v } from './m/m.js'; window.modulo = v;</script>",
        ),
        ("/a.js", "Content-Type: text/javascript\r\n", "var externo = 'ext';"),
        ("/b.js", "Content-Type: text/javascript\r\n", "self.asy = 'async';"),
        ("/m/m.js", "Content-Type: text/javascript\r\n", "import w from '../n.js'; export const v = w + 1;"),
        ("/n.js", "Content-Type: text/javascript\r\n", "export default 41;"),
    ]);
    let mut t = Tab::open(&s.base);
    t.until("fim", |t| t.text().contains("fim 42async"));
    let text = t.text();
    assert!(
        text.contains("agora BODY") && text.contains("escrito"),
        "{text}"
    );
    assert!(
        text.contains("2/true/rgb(255, 0, 0)/true/dois/ext/number"),
        "{text}"
    );
    assert_eq!(t.frame.title.as_deref(), Some("pronto"));
    assert!(t.log.is_empty(), "{:?}", t.log);
}

#[test]
fn timers_fetch_and_storage() {
    let s = serve(&[
        (
            "/",
            "",
            "<body><p id=p></p><script>
             const out = (s) => { document.getElementById('p').append(' ' + s); };
             let n = 0;
             const i = setInterval(() => { if (++n === 3) { clearInterval(i); out('tres'); } }, 5);
             (async () => {
               const r = await fetch('/d.json', { method: 'POST', body: JSON.stringify({ a: 1 }),
                 headers: { 'Content-Type': 'application/json' } });
               const d = await r.json();
               out(r.status + d.nome + r.headers.get('x-y'));
               localStorage.setItem('k', 'v'); localStorage.outro = 2;
               out(localStorage.getItem('k') + localStorage.length + Object.keys(localStorage));
               document.cookie = 'c=1; path=/'; out(document.cookie);
               const x = new XMLHttpRequest(); x.open('GET', 'd.json'); x.responseType = 'json';
               x.onload = () => out('xhr' + x.response.nome + x.status); x.send();
               try { await fetch('/nao'); out('sem erro ' + (await fetch('/nao')).ok); } catch (e) { out(e); }
               try { await fetch('http://127.0.0.1:1/'); } catch (e) { out(e.name); }
               const u = new URL('../b?x=1&y=2#z', 'https://a.com/c/d'); u.searchParams.set('x', 'é');
               out(u.href);
               requestAnimationFrame(() => out('quadro'));
             })();
             Promise.reject(new Error('solta'));
             </script>",
        ),
        ("/d.json", "Content-Type: application/json\r\nX-Y: z\r\n", "{\"nome\":\"ana\"}"),
    ]);
    let mut t = Tab::open(&s.base);
    t.until("quadro", |t| {
        ["quadro", "tres", "xhrana200"]
            .iter()
            .all(|w| t.text().contains(w))
    });
    let text = t.text();
    for expected in [
        "200anaz",
        "v2k,outro",
        "c=1",
        "sem erro false",
        "TypeError",
        "https://a.com/b?x=%C3%A9&y=2#z",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(t.log.iter().any(|l| l.contains("solta")), "{:?}", t.log);
    let seen = s.seen.lock().unwrap();
    assert!(seen
        .iter()
        .any(|r| r.starts_with("POST /d.json") && r.ends_with("{\"a\":1}")));
}

#[test]
fn other_origins_are_closed() {
    let other = serve(&[
        ("/aberto", "Access-Control-Allow-Origin: *\r\n", "sim"),
        ("/fechado", "", "segredo"),
    ]);
    let s = serve(&[(
        "/",
        "",
        "<p id=p></p><script>
         const base = location.hash.slice(1), out = (s) => document.getElementById('p').append(s + ' ');
         (async () => {
           out(await (await fetch(base + '/aberto')).text());
           for (const o of [{}, { mode: 'no-cors' }, { headers: { 'X-A': '1' } }]) {
             try { out('[' + await (await fetch(base + '/fechado', o)).text() + ']'); } catch { out('nao'); }
           }
           out('fim');
         })();
         </script>",
    )]);
    let mut t = Tab::open(&format!("{}/#{}", s.base, other.base));
    t.until_text("fim");
    assert!(t.text().contains("sim nao [] nao"), "{}", t.text());
    let seen = other.seen.lock().unwrap();
    assert!(seen.last().unwrap().starts_with("OPTIONS "), "{seen:?}");
}

#[test]
fn events_bubble_and_can_be_prevented() {
    let s = serve(&[(
        "/",
        "",
        "<body><div id=d><a href=/x>elo</a> <button onclick=\"log.push('attr')\">botao</button></div>
         <p id=p>-</p><script>
         var log = [];
         const show = () => { p.textContent = log.join(','); };
         const p = document.getElementById('p'), d = document.getElementById('d');
         d.addEventListener('click', (e) => log.push('cap' + e.eventPhase), true);
         d.addEventListener('click', (e) => { log.push(e.target.tagName + e.currentTarget.id); e.preventDefault(); show(); });
         d.addEventListener('click', () => log.push('nunca2'), { once: true, passive: true });
         document.querySelector('button').addEventListener('click', { handleEvent() { log.push('obj'); } });
         </script>",
    )]);
    let mut t = Tab::open(&s.base);
    t.until_text("botao");
    t.click("botao");
    t.until_text("cap1,attr,obj,BUTTONd");
    t.click("elo");
    t.until_text("cap1,Ad");
    assert_eq!(t.url, format!("{}/", s.base));
}

#[test]
fn forms_are_filled_checked_and_sent() {
    let s = serve(&[
        (
            "/",
            "",
            "<form action=/ok method=post>
             <p><label>nome <input name=n required></label></p>
             <p><label>aceito <input type=checkbox name=c value=sim></label></p>
             <p><select name=s><option value=1>primeiro<option value=2>segundo</select></p>
             <p><button name=b value=v>enviar</button></p></form>",
        ),
        ("/ok", "", "<p>recebido</p>"),
    ]);
    let mut t = Tab::open(&s.base);
    t.until_text("enviar");
    t.click("enviar");
    t.until_text("Preencha este campo");
    t.click("nome");
    for k in ["J", "o", "x", "Backspace", "ã", "o", " ", "&"] {
        t.press(k);
    }
    t.until_text("João &");
    t.click("aceito");
    t.click("primeiro");
    t.until_text("segundo");
    t.click("segundo");
    t.until("fechou", |t| !t.text().contains("primeiro"));
    t.click("enviar");
    t.until_text("recebido");
    let seen = s.seen.lock().unwrap();
    let post = seen.iter().find(|r| r.starts_with("POST /ok")).unwrap();
    assert!(post.ends_with("n=Jo%C3%A3o+%26&c=sim&s=2&b=v"), "{post}");
}

#[test]
fn history_goes_back_and_forward() {
    let s = serve(&[
        (
            "/",
            "",
            "<p>primeira</p><a href=/b?q=1>seguinte</a><p id=e>-</p><script>
             onpopstate = (e) => { document.getElementById('e').textContent = 'estado ' + JSON.stringify(e.state); };
             if (!location.search) { history.pushState({ a: 1 }, '', '?p'); history.pushState({ a: 2 }, '', '?q'); }
             </script>",
        ),
        ("/b", "", "<p>segunda</p>"),
    ]);
    let mut t = Tab::open(&s.base);
    t.until("url", |t| {
        t.url.ends_with("?q") && t.text().contains("seguinte")
    });
    t.session.send(Input::Go(-1));
    t.until_text("estado {\"a\":1}");
    assert!(t.url.ends_with("/?p"));
    t.click("seguinte");
    t.until_text("segunda");
    t.session.send(Input::Go(-1));
    t.until_text("primeira");
    t.session.send(Input::Go(1));
    t.until_text("segunda");
    assert!(t.url.ends_with("/b?q=1"));
}

#[test]
fn dialogs_wait_for_the_user() {
    let s = serve(&[(
        "/",
        "",
        "<p id=p>-</p><script>setTimeout(() => {
         const n = prompt('Seu nome?', 'Ana'), c = confirm('Certo?');
         document.getElementById('p').textContent = 'resposta ' + n + c;
         }, 1)</script>",
    )]);
    let mut t = Tab::open(&s.base);
    t.until_text("Seu nome?");
    t.press("B");
    t.press("Enter");
    t.until_text("Certo?");
    t.click("Cancelar");
    t.until_text("resposta Bfalse");
}

#[test]
fn endless_scripts_can_be_left() {
    let s = serve(&[
        (
            "/",
            "",
            "<p>presa</p><script>for (;;) document.title;</script>",
        ),
        ("/b", "", "<p>livre</p>"),
    ]);
    let mut t = Tab::open(&s.base);
    t.until_text("presa");
    t.session.send(Input::Navigate(format!("{}/b", s.base)));
    t.until_text("livre");
}

#[test]
fn observers_and_custom_elements() {
    let s = serve(&[(
        "/",
        "",
        "<style>#longe{margin-top:3000px;height:50px;width:40%}</style>
         <ola-mundo nome=ana></ola-mundo><p id=p>-</p><div id=longe>longe</div><script>
         const log = [], p = document.getElementById('p');
         const add = (s) => { log.push(s); p.textContent = log.join(' '); };
         customElements.define('ola-mundo', class extends HTMLElement {
           static observedAttributes = ['nome'];
           connectedCallback() { this.innerHTML = '<b>ola ' + this.getAttribute('nome') + '</b>'; }
           attributeChangedCallback(n, a, b) { this.vistos = (this.vistos || '') + b; }
         });
         const e = document.querySelector('ola-mundo'); e.setAttribute('nome', 'bia'); 
         new IntersectionObserver((l) => add('visto' + l[0].isIntersecting)).observe(document.getElementById('longe'));
         new ResizeObserver((l) => add('largura' + l[0].contentRect.width)).observe(document.getElementById('longe'));
         const m = new MutationObserver((l) => { add('mudou' + l.length + l[0].type + e.vistos); m.disconnect(); });
         m.observe(document.body, { childList: true, subtree: true, attributes: true });
         e.setAttribute('x', 1); e.append('y');
         </script>",
    )]);
    let mut t = Tab::open(&s.base);
    t.until("observadores", |t| {
        ["ola ana", "vistofalse", "largura", "mudou2attributesanabia"]
            .iter()
            .all(|w| t.text().contains(w))
    });
    t.session.send(Input::Scrolled(2800.0));
    t.until_text("vistotrue");
}

#[test]
fn shadow_trees() {
    let s = serve(&[(
        "/",
        "",
        "<p>fora</p><x-a z=1 b=2 a=3><b>luz</b></x-a><pre id=out></pre><script>
         const log = [], sheet = new CSSStyleSheet();
         sheet.replaceSync('p { color: rgb(1, 2, 3) } :host { display: block }');
         customElements.define('x-a', class extends HTMLElement {
           constructor() {
             super();
             const r = this.attachShadow({ mode: 'open' });
             r.innerHTML = '<p>dentro</p><i><slot></slot></i>';
             r.adoptedStyleSheets = [sheet];
             r.querySelector('slot').addEventListener('slotchange', (e) => log.push('slot' + e.target.assignedElements().length));
             r.addEventListener('oi', (e) => log.push(e.target.localName + e.composedPath().length));
           }
         });
         const a = document.querySelector('x-a'), p = a.shadowRoot.querySelector('p'), b = a.firstChild;
         document.addEventListener('oi', (e) => log.push(e.target.localName + '!'));
         p.dispatchEvent(new Event('oi', { bubbles: true }));
         p.dispatchEvent(new Event('oi', { bubbles: true, composed: true }));
         const color = (e) => getComputedStyle(e).color;
         log.push(document.querySelectorAll('p').length, a.getAttributeNames().join(''),
           color(p) === 'rgb(1, 2, 3)', color(document.querySelector('p')) !== color(p),
           b.assignedSlot.localName, a.shadowRoot.host === a, p.isConnected,
           p.getRootNode() === a.shadowRoot, p.getRootNode({ composed: true }) === document,
           a.innerHTML, a.childNodes.length);
         setTimeout(() => { document.getElementById('out').textContent = log.join(' '); }, 0);
         </script>",
    )]);
    let mut t = Tab::open(&s.base);
    let expected = "p2 p7 x-a! 1 zba true true slot true true true true <b>luz</b> 1 slot1";
    t.until("sombra", |t| t.text().contains("slot1"));
    assert!(t.text().contains(expected), "{}", t.text());
    assert!(t.text().contains("dentro") && t.text().contains("luz"));
}

#[test]
fn async_scripts_wait_for_the_ones_before() {
    let s = serve(&[
        (
            "/",
            "",
            "<pre id=out></pre><script src=/slow.js></script><script async src=/fast.js></script>",
        ),
        (
            "/slow.js",
            "Content-Type: text/javascript\r\n",
            "window.a = 'antes';",
        ),
        (
            "/fast.js",
            "Content-Type: text/javascript\r\n",
            "document.getElementById('out').textContent = window.a + ' depois';",
        ),
    ]);
    let mut t = Tab::open(&s.base);
    t.until_text("antes depois");
}

#[test]
fn elements_with_an_id_are_global() {
    let s = serve(&[(
        "/",
        "",
        "<p id=caixa>x</p><p id=name>y</p><script>
         let vago; try { nada; } catch (e) { vago = e.name; }
         caixa.textContent = [typeof nada, vago, 'caixa' in window, window.caixa === caixa,
           typeof name, window instanceof EventTarget, typeof addEventListener].join(' ');
         </script>",
    )]);
    let mut t = Tab::open(&s.base);
    t.until_text("undefined ReferenceError true true string true function");
}
