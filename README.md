# Rusty Browser

Navegador leve escrito em Rust, com motor próprio de HTML, CSS e layout. Pinta só o que mudou, usa caches com teto de memória e fica em 0% de CPU quando parado.

> Projeto experimental. Faltam proteções como CSP e SRI: não use para banco ou contas importantes.

## Compilar e usar

Precisa do Rust 1.91 ou mais novo e de um compilador C (usado pelo `ring`, do HTTPS). Testado no Windows 11.

```sh
cargo build --release
./target/release/rust-lite-browser https://www.rust-lang.org/
```

Sem janela, salvando uma imagem da página:

```sh
rust-lite-browser --headless --screenshot pagina.png https://www.rust-lang.org/
```

`--help` mostra as outras opções.

## O que funciona

- Abas, histórico, formulários, cookies e busca na página.
- JavaScript (motor [Boa](https://github.com/boa-dev/boa)), React e Shadow DOM.
- Flex, grid, tabelas, floats, SVG, gradientes, sombras e recorte.

## O que não funciona

- Vídeo, áudio, canvas, WebGL, WebSocket, Workers, iframes e envio de arquivos.
- Fontes da web, modo escuro, animações CSS e `position: sticky`.
- Sites pesados são lentos: o JavaScript é interpretado, não compilado.

## Organização

| Pasta | Conteúdo |
|---|---|
| `crates/core-dom`, `css-style`, `layout`, `paint` | documento, estilos, layout e pintura |
| `crates/bounded-cache`, `incremental-render` | cache com teto em bytes e repintura parcial |
| `crates/session` | uma aba: JavaScript, eventos, navegação |
| `crates/browser-app` | janela e modo sem janela |
| `vendor/` | `boa_ast` e `boa_parser` 0.22.0, com uma correção cada |

## Testes

```sh
cargo test --workspace
```

## Licença

MIT. Partes vêm do [Falco](https://github.com/poxk/Falco) (`LICENSE-FALCO`). As cópias em `vendor/` são do Boa, sob MIT ou Unlicense (`vendor/LICENSE-MIT`).
