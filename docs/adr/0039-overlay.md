# 0039 — Overlay por cima dos jogos

- **Status:** proposta (passa a aceita quando os casos M20 a M24 e A24 passarem na noite de teste da 1.0)
- **Data:** 2026-12

## Contexto

O Kid pediu em 13/12 que a 1.0 tenha um overlay para jogos e aplicativos em tela cheia: o cartão da sala de voz,
quem fala, o aviso de mudo, as notificações e, aberto por um atalho, os controles da sala e da transmissão. O desenho
está no canvas (linha "Overlay", dez quadros e Configurações › Overlay).

Há dois jeitos de pôr algo por cima de um jogo. **Injetar** no processo do jogo e desenhar dentro do DirectX ou do
Vulkan (o overlay antigo do Discord, o da Steam) funciona até na tela cheia exclusiva, mas é código nativo por API
gráfica, quebra com atualização de jogo e é exatamente o que os anti-cheats de kernel (Vanguard, EAC, BattlEye)
procuram. **Uma janela por cima**, transparente e sempre no topo, não toca no jogo: funciona em janela, na tela cheia
sem bordas e na "tela cheia" que o Windows 10 e 11 convertem em sem bordas (a maioria dos jogos DirectX 11 e 12 de
hoje), mas não aparece na tela cheia exclusiva de verdade.

## Decisão

**Uma janela por cima, sem injeção** (escolha do Kid no cartão de decisão, 13/12). Para o anti-cheat, o overlay é uma
janela qualquer do Windows.

**A janela.** Uma terceira janela do Tauri, `overlay` (`overlay/mod.rs`, página `overlay.html`, capability própria),
como a dos avisos (ADR 0022): sem borda, transparente, sempre no topo, fora da barra de tarefas e do Alt+Tab
(`WS_EX_TOOLWINDOW`). Nasce escondida no `setup` e carrega a página uma vez só. Ela ocupa o monitor do jogo inteiro; a
página desenha os cartões nos cantos.

**Fora da captura.** `WDA_EXCLUDEFROMCAPTURE` sempre, não só transmitindo uma tela como a janela principal: o overlay
nunca aparece na transmissão, no print nem no OBS.

**Quando aparece** (`overlay/decide.rs`, lógica pura). Uma thread própria olha a janela em primeiro plano a cada
500 ms. O overlay aparece quando ela é um jogo reconhecido (ADR 0033, pela lista de abertos ou pelo catálogo) ou cobre
o monitor inteiro, menos a área de trabalho, a barra de tarefas e o próprio Ashtar. Com a janela principal na frente,
some; com outra janela do Ashtar na frente (o próprio overlay aberto), fica como está. A thread é do overlay, e não a
da atividade: aquela para quando a chave de Atividade desliga, e o overlay não pode parar junto.

**Tela cheia exclusiva.** Com o `SHQueryUserNotificationState` em `QUNS_RUNNING_D3D_FULL_SCREEN`, o overlay não
abre (para não tirar o jogo da tela cheia nem piscar), e o jogo fica na lista das configurações com o aviso "use sem
bordas".

**Dois modos.** No **passivo**, a janela deixa o mouse passar (`set_ignore_cursor_events`) e o clique não pega o
foco (`WS_EX_NOACTIVATE`). O Tauri refaz o estilo da janela ao mudar o mouse e ao mostrá-la, então o
`WS_EX_NOACTIVATE` é posto de novo depois de cada uma dessas chamadas. **Aberto** pelo atalho `overlay` (padrão
`Alt+\``), a janela recebe o mouse e o teclado e toma o foco; como o jogo é quem está na frente, a troca liga a fila
de entrada da janela da frente à da thread durante o `SetForegroundWindow` (`AttachThreadInput`). O Esc, o clique
fora dos cartões ou o atalho de novo fecham e devolvem o foco à janela do jogo, guardada ao abrir. Com o overlay
aberto e em foco, o gancho do teclado não vê as teclas (como na janela principal): a página manda as teclas ao Rust
pelo mesmo `shortcuts_input`.

**Escondida sem nada a mostrar.** A janela só fica visível com um alvo **e** algo a mostrar: a página diz ao Rust
(`overlay_content`) se tem voz, transmissão, aviso ou notificação. Fora da voz e sem notificação, ela não custa nada
ao jogo. A página não tem animação contínua: o anel de quem fala muda por classe, e o tempo no ar só conta de segundo
em segundo transmitindo.

**Quem manda é a janela principal.** A sessão, a voz (LiveKit) e a transmissão continuam só nela. Com o overlay ativo,
ela publica o resumo (`overlay:state`: a sala e quem está, quem fala, o mudo e o surdo, o aviso de mudo, a transmissão
com o tempo e quem assiste, as salas do grupo) direto para o overlay, pelo `emitTo` do JavaScript. O overlay devolve
só pedidos (`overlay:action`: mutar, surdo, sair, entrar numa sala, transmitir, qualidade, áudio, pausar, parar), que
a principal faz como os botões do painel. O Transmitir do overlay usa o mesmo caminho do cartão do jogo (v0.8), na
janela do jogo e com as últimas configurações. O overlay não fala com a API nem com a LiveKit.

**As notificações.** Com o overlay ativo, o `notification_show` leva o cartão a ele em vez da janela dos avisos (que
o `is_quiet` calaria na tela cheia). Por padrão só menções e conversas privadas, sem o texto da mensagem (a pessoa
pode estar transmitindo). A ligação recebida continua na janela dos avisos, que já aparece por cima de tudo.

**As configurações** ficam no Rust, em `overlay.json` na pasta de dados (como o `activity.json`), porque é o Rust
que decide mostrar: a chave geral, aplicativos em tela cheia ou só jogos, o canto do cartão de voz, todos ou só quem
fala, a opacidade (40%), o aviso de mudo, as notificações, o lugar dos cartões fixados e a lista de jogos e
aplicativos onde o overlay já abriu, cada um com a sua chave.

## Consequências

- Na tela cheia exclusiva de verdade não há overlay. Quem quiser precisa pôr o jogo em sem bordas; a lista das
  configurações avisa por jogo.
- O critério de desempenho é medido no caso M24: menos de 3% de fps e menos de 150 MB de memória da janela.
- Um jogo que captura o mouse continua com ele no modo passivo; no aberto, o jogo perde o foco como num Alt+Tab
  (sem bordas, isso não tira o jogo da tela).
- Assistir a transmissão de alguém fixada no overlay ficou fora da 1.0: precisa de uma segunda conexão na LiveKit só
  para assistir (o vídeo não passa de uma janela para outra). Está no `BACKLOG.md`.
- O atalho padrão é `Alt+X`. O canvas usava `Alt+\``, mas no ABNT2 a crase é tecla
  morta; e `Alt+Z` já é o overlay da AMD e da NVIDIA (Kid, 13/12). Dá para trocar em Configurações › Atalhos ou › Overlay.
