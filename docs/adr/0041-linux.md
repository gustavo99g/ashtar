# 0041 — A base do Linux

> A [0042](0042-linux-completo.md) (v1.2) põe a voz, a transmissão e o resto no Linux, e troca o pacote e o CI.

- **Status:** proposta (passa a aceita quando o caso L01 passar)
- **Data:** 2026-12

## Contexto

O Kid pediu em 17/12 que o Linux comece na 1.1, junto dos clipes. Até a 1.0 o crate do desktop não compilava fora do
Windows: as dependências do Windows não tinham `cfg`, e vários módulos fora de `media/platform/win32/` chamavam o
Windows direto. O plano está em `docs/plans/v1.1-clipes-e-linux.md` (decisões 22 a 25).

## Decisão

**O que entra:** o app compila, abre, entra pelo convite e usa o chat, os arquivos, as conversas privadas e as
configurações. **A voz e a transmissão ficam de fora:** o WebKitGTK das distribuições vem sem WebRTC (bug 274711 do
WebKit), então o `livekit-client` não roda no WebView. Ao entrar numa sala, o app mostra que a voz ainda não funciona
no Linux (`lib/platform.ts`).

**Tudo o que é do Windows fica atrás de `cfg(windows)`:** `windows`, `windows-sys`, `wasapi`, `webview2-com` e o
`livekit` (o publicador nativo) vão para `[target.'cfg(windows)'.dependencies]`; o publicador e a transmissão nativa
são só do Windows (fora dele, `start_native` responde `Unsupported`); as permissões e o processo do WebView2 têm a
versão vazia. Os avisos de código sem uso fora do Windows são liberados no crate inteiro (`lib.rs`), e o CI do Windows
continua barrando os do Windows.

**A identidade:** a chave do computador é aleatória, criada na primeira vez e guardada em
`$XDG_DATA_HOME/com.gustavo99g.ashtar/device-key` (ou `~/.local/share/...`), só legível pelo dono (modo 600). O
`/etc/machine-id` ficou de fora porque qualquer programa do computador lê, e a chave tem que ser secreta.

**O overlay não nasce no Linux:** nem a janela nem a tarefa dele. Pedir ao `tao` que o mouse passe por uma janela
ainda escondida derruba o app no GTK.

**CI e pacote:** o `ci-linux.yml` roda no Ubuntu 24.04 o `cargo fmt`, o `clippy` e os testes do desktop, e abre o app
numa tela virtual para conferir que ele continua aberto; com a opção
`package`, gera o `.deb` e o AppImage como artefato do workflow, fora do updater e do `/download`.

## Consequências

- O CI do Linux só aparece no Run workflow depois de chegar no branch padrão.
- O que é só do Windows (overlay, atividade, atalhos globais, iniciar com o sistema) ainda aparece nas Configurações
  do Linux e não faz nada; esconder fica para depois.
- A voz no Linux vai exigir a voz no Rust (o SDK da LiveKit), numa fase própria.
