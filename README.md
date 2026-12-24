# Rusty Browser

Navegador para Windows com cara de Chrome, feito para gastar pouca memória e processador. São dois programas:

| Programa | Motor | Para quê |
|---|---|---|
| `rusty-browser` | Chromium (WebView2, que já vem no Windows 11) | uso normal: YouTube, vídeo, qualquer site |
| `rusty-browser-lite` | próprio, em Rust | páginas de texto, gastando o mínimo |

O motor Chromium é da Microsoft/Google, em C++, e não faz parte deste repositório. O que está aqui, em Rust, é o resto: janela, abas, barra, favoritos, histórico, bloqueador e a economia de recursos.

> Projeto experimental. O modo leve não tem proteções como CSP e SRI: não o use para banco ou contas importantes.

## Compilar e usar

Precisa do Rust 1.91 ou mais novo e de um compilador C (usado pelo `ring`, do HTTPS do modo leve). Testado no Windows 11.

```sh
cargo build --release
./target/release/rusty-browser https://www.youtube.com/
```

Atalhos como no Chrome: Ctrl+T, Ctrl+W, Ctrl+Shift+T, Ctrl+L, Ctrl+D, Ctrl+H, Ctrl+J, Ctrl+F, F5 e F11.

## Como economiza

- Barra, abas e página inicial são desenhadas em Rust. O Chromium só abre com o primeiro site: até lá são cerca de 22 MB.
- Abas da última sessão voltam dormindo e só carregam quando clicadas.
- Aba escondida para de desenhar na hora e congela em 20 segundos. Espera 5 minutos se pede confirmação ao sair, tem arquivo escolhido, pode notificar ou ainda carrega. Depois de 15 minutos é fechada e fica só o endereço, a não ser que tenha texto digitado ou um download.
- Aba que toca som não descansa.
- Com um jogo ou outro programa cobrindo toda a janela, a página para de desenhar.
- Anúncios e rastreadores conhecidos são bloqueados antes de baixar (dá para desligar no menu).

### Medidas

Processos somados, memória privada em uso, um computador, 23/12/2026. Mesmos sites (YouTube, Wikipédia, G1, GitHub, UOL, Reddit), perfis novos, 45 segundos depois de abrir:

| | Rusty Browser | Chrome |
|---|---|---|
| 6 abas, janela visível | 488 MB | não medido |
| 6 abas, janela coberta | 149 MB | 929 e 961 MB |
| 1 aba do YouTube, visível | 524 MB | 518 MB |
| 1 aba do YouTube, coberta | 301 MB | 377 e 458 MB |

Com uma aba só, o gasto é o do Chrome. A memória *reservada* (que inclui o que o Windows tirou da RAM) é parecida nos dois: cerca de 1,2 GB com 6 abas. São uma ou duas medições de cada; sites mudam, e os números variam.

## O que falta

- Conta do Google e sincronização, extensões da loja, lista de sugestões na barra, vários perfis, janela anônima.
- Um envio de arquivo numa aba escondida pode parar ao congelar, se o site não pedir confirmação ao sair.

## Modo leve

Tem abas, histórico, formulários, cookies, busca na página, JavaScript (motor [Boa](https://github.com/boa-dev/boa)), React, Shadow DOM, flex, grid, tabelas e SVG. Não tem vídeo, áudio, canvas, WebGL, WebSocket, Workers, iframes, envio de arquivos, fontes da web, animações CSS nem `position: sticky`. Sites pesados são lentos: o JavaScript é interpretado.

Também funciona sem janela, salvando uma imagem da página:

```sh
rusty-browser-lite --headless --screenshot pagina.png https://www.rust-lang.org/
```

## Organização

| Pasta | Conteúdo |
|---|---|
| `crates/chromium-app` | `rusty-browser`: janela, abas e economia, sobre o Chromium |
| `crates/browser-app` | `rusty-browser-lite`: janela e modo sem janela |
| `crates/core-dom`, `css-style`, `layout`, `paint` | documento, estilos, layout e pintura |
| `crates/bounded-cache`, `incremental-render` | cache com teto em bytes e repintura parcial |
| `crates/session` | uma aba do modo leve: JavaScript, eventos, navegação |
| `vendor/` | `boa_ast` e `boa_parser` 0.22.0, com uma correção cada |

## Testes

```sh
cargo test --workspace
```

## Licença

MIT. Partes vêm do [Falco](https://github.com/poxk/Falco) (`LICENSE-FALCO`). As cópias em `vendor/` são do Boa, sob MIT ou Unlicense (`vendor/LICENSE-MIT`).
