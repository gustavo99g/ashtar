# 0042 — O Ashtar inteiro no Linux

- **Status:** proposta (passa a aceita quando o roteiro L02 a L12 passar no Arch do Kid)
- **Data:** 2026-12
- **Muda:** a [0041](0041-linux.md), que deixava a voz, a transmissão e o overlay fora do Linux.

## Contexto

O Kid passou a usar só o Linux (Arch, Wayland, Noctalia no compositor Umbriel, RX 9070 XT) e pediu em 28/12 que o app
seja 100% utilizável lá. Só ele muda: o grupo continua no Windows, e ninguém testa o Windows à mão. Então nada do que
roda no Windows pode mudar. O WebKitGTK continua sem WebRTC, e é nele que o Tauri 2 desenha a interface no Linux.

## Decisão

**A interface roda no Electron, só no Linux** (`desktop/shell/`, `src-tauri/src/shell/`). O processo do Ashtar continua
sendo o do Tauri 2, com todos os comandos; ele abre o `electron` do sistema e os dois conversam por um socket. O
`preload.cjs` dá à página o mesmo `__TAURI_INTERNALS__`, então o React não sabe em qual está. Ficaram de fora o Tauri 3
com o CEF (mudaria o Windows junto) e a voz em Rust (refazer câmera, ligações e exibição de vídeo só para o Linux).
Sem o Electron instalado, o app abre no WebKitGTK como na 1.1, só com o chat.

**A transmissão** (`media/platform/linux/`) usa o mesmo publicador do Windows:

- quem escolhe a tela ou a janela é o diálogo do compositor (portal ScreenCast). No Wayland o app não enxerga as
  janelas, então não há lista nem miniaturas no nosso seletor;
- os quadros vêm pelo PipeWire e são codificados em H.264 na placa (GStreamer, VA-API). Sem o encoder da placa, vão
  crus e o libwebrtc codifica em VP8, sem clipes, como no plano B do Windows. `ASHTAR_ENCODER=software` força isso;
- o som é ligado nó a nó no PipeWire: o de um programa, ou o de todos menos o Ashtar. Os nós são lidos pelo `pw-dump`
  e ligados pelo `pw-link`, e não pela biblioteca do PipeWire: o libwebrtc traz dentro dele funções vazias com os
  mesmos nomes (`pw_*`), e o app morria ao chamá-las.

**Os atalhos globais** têm dois caminhos (`shortcuts/`). Pelo portal GlobalShortcuts, o compositor pede a aprovação de
cada combinação e avisa quando ela é apertada e solta; ele não aceita botão do mouse nem tecla comum sozinha. Se a
pessoa entrou no grupo `input`, o app lê o teclado e o mouse direto e vale tudo, como no Windows. O app nunca pede essa
permissão sozinho: ela deixa qualquer programa da pessoa ler o teclado.

**O overlay e os avisos** são superfícies do `layer-shell` (`layer.rs`), a mesma da barra do sistema, e aparecem por
cima da tela cheia. A janela da frente e o tempo parado vêm do compositor (`wayland.rs`), e a volta da suspensão, do
`logind`. O Wayland não deixa o app se tirar de uma captura: quem quer o overlay fora da transmissão da tela inteira
pede isso ao compositor, pelos nomes `ashtar-overlay` e `ashtar-notifications`.

**O som da janela** sai sozinho. O portal não diz ao app de quem é a janela escolhida, mas guarda um registro para repetir
a escolha, e o do Umbriel traz o `app_id` e o título. O Ashtar lê o registro, acha o programa e apaga o registro ao soltar
a fonte. Em outro compositor, ou num Flatpak, vai o som de tudo, com um aviso, e a pessoa escolhe o programa na lista.

**Os jogos** são reconhecidos pelo `/proc`. Num jogo do Wine ou do Proton, o `.exe` da linha de comando vira o caminho de
verdade, e valem as mesmas fontes do Windows, mais o Heroic.

**O pacote é o do Arch** (`packaging/arch/`), publicado no mesmo release do Windows. O app não se atualiza sozinho no
Linux: ele avisa que há versão nova e mostra o comando do `pacman`, porque instalar precisa da senha do administrador.

**A chave do computador é a mesma do Windows** (ADR 0013), calculada do UUID e do serial da placa, para quem tem os dois
sistemas no mesmo PC usar uma conta só. O Linux só mostra essa tabela ao root: o pacote instala uma regra do
`systemd-tmpfiles` que libera a leitura. Sem ela, ou com a placa sem identificação, vale a chave aleatória da 0041.

## Consequências

- Com a regra do pacote, qualquer programa do computador lê o serial da placa, como já é no Windows.

- O app depende do pacote `electron` da distribuição. Uma versão nova dele pode trazer um defeito que o Windows não tem.
- Compilar exige o clang 21 ou mais novo (o libwebrtc da LiveKit). Por isso o CI do Linux roda num contêiner do Arch, e
  não mais no Ubuntu; o `.deb` e o AppImage da 0041 saíram.
- O overlay e o Ausente automático dependem de protocolos que o GNOME não tem. Nele, ficam desligados.
- O cursor na transmissão é escolhido antes do diálogo do compositor: ligá-lo ou desligá-lo no meio não dá.
