# Plano — v1.0: Primeira versão estável

> As pendências estão em [`NOTES.md`](NOTES.md). O plano da v0.9 está em
> [`docs/plans/v0.9-release-candidate.md`](docs/plans/v0.9-release-candidate.md).

A 1.0 tem duas metades. A primeira é um recurso só, pedido pelo Kid em 13/12: o **overlay**, por cima de jogos e
aplicativos em tela cheia, com o cartão da sala de voz, o aviso de mudo, as notificações e, aberto pelo atalho, os
controles da sala e da transmissão. O desenho já existe no canvas (linha "Overlay", dez quadros e as Configurações ›
Overlay). A segunda é a que o roadmap sempre previu: **provar** que o Ashtar aguenta ser a ferramenta principal do
grupo. A 0.9 deixou abertas a restauração testada (Etapa 9), a noite de teste com o roteiro (Etapa 12) e as correções
até o estável (Etapa 13), e o `docs/testes-rc.md` não tem nenhum caso anotado. Junto entra o que ficou pendente nas
outras conversas e branches (lista em "O que já existe").

O overlay sai como a **`1.0.0`** (Kid, 13/12), pelo beta e depois pelo estável, junto com o "O que há de novo" da
1.0. A noite de teste e o período de uso vêm depois, já na 1.0: cada falha sai como `1.0.x`. A fase termina quando a
`1.0.x` que passou pelo roteiro e pelas duas semanas de uso estiver no estável, com os documentos em dia.

| Parte | O que é | Mexe em |
|---|---|---|
| 1 | Pendências: o que está na `dev` e nas branches, o backup, a restauração e as chaves | deploy, docs, app |
| 2 | Overlay: a janela, quando aparece, os cartões, o atalho, as configurações | Rust e app |
| 3 | Teste com o grupo: o roteiro inteiro com o overlay, a noite de medição e as correções | tudo |
| 4 | Período de uso: duas semanas com o overlay, o Ashtar como ferramenta principal | uso, NOTES |
| 5 | Documentos da 1.0 e a rotina depois dela | docs, CI |

**Objetivo da fase:** o overlay funciona por cima dos jogos do grupo sem custar fps nem mexer com anti-cheat; o roteiro
inteiro passa numa versão só; o servidor volta inteiro de um backup; e o grupo passa duas semanas seguidas, com o overlay, sem voltar
ao Discord para nada que o Ashtar cobre.

**Fora do escopo:** injetar o overlay dentro do jogo (decisão 9, escolha do Kid); assistir a transmissão de alguém
fixada no overlay (o quadro "Overlay — assistindo por cima do jogo", decisão 16); os itens pequenos do `BACKLOG.md`
(decisão 23); as ideias do documento "Ashtar: ideias de novas funcionalidades" (reações flutuantes, bot de música,
YouTube junto); clipes e replay (v1.1); Linux, assinatura de código e o resto de "Depois da v1.0"; o Transmissor do
Odin 3 como requisito (decisão 26); a cópia dos anexos e das prévias (decisão do Kid, 24/11).

Base: a `dev` com a `0.9.2` e o PR #50 do Transmissor (`2b4c87d`, 13/12). A `main` está na `0.9.0` (PR #47). Em cada
etapa que mexer em código, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` e `cargo test` (em `api/`
e em `desktop/src-tauri/`) e `pnpm lint`, `pnpm build` e `pnpm test` (em `desktop/`) devem passar, também pelo hook
de pre-push. A branch da fase é a `feature/1.0`, a partir da `dev` (o código da 1.0 foi feito na
`claude/project-thread-9z6md5`, PR #51).

## O que já existe

Levantado na `dev` (`2b4c87d`) e nas conversas anteriores, para o plano não refazer.

**Pendências de outras conversas e branches**

- **A `0.9.1`, a `0.9.2` e o aparelho de transmissão** (ADR 0038, PRs #46, #48, #49 e #50) estão só na `dev`. A
  `main` (estável) tem a `0.9.0`: quem está no estável não vê a entrada do Odin na sala, e a tela cheia ainda deixa a
  faixa da barra de tarefas.
- **O PR #50** (a recuperação em degraus da tela preta do Odin) foi mergeado na `dev`, mas o Kid ainda não disse em
  qual degrau a recuperação parou quando a imagem ficou preta no beta (conversa do Odin, 30/11).
- **A branch `claude/project-thread-2p1ggr`** tem dois commits do `backup.sh` (18/11) que nunca entraram: aceitar o
  endpoint inteiro do R2 em `R2_ACCOUNT_ID` e trocar o `copyto` por `rclone sync` da pasta inteira. O segundo **não
  pode entrar como está**: desde a v0.9 os arquivos vão para `{prefixo}/files/` no mesmo lugar, e o `sync` apagaria
  essa pasta do R2 (decisão 3). Não se sabe se a VPS roda o `backup.sh` da `dev` ou o dessa branch.
- **A branch `feature/0.8`** tem um commit (`858da4a`, "Tela cheia: avisa a barra de tarefas") que entrou na 0.9 por
  outro commit (`be55bdd`). Não tem nada a aproveitar; só apagar depois (decisão 27).
- **A conversa da VPS** (18/11) pediu ao Kid desligar o Tailscale Funnel e o backup do PC de casa, e um teste de
  restauração "com calma". O Kid confirmou em 13/12 que tudo roda na VPS; a restauração continua sem registro.
- **A conversa da 0.8** (25/11) ofereceu tirar do log o `ERROR failed to negotiate the publisher`, que aparece no fim
  de toda transmissão e é inofensivo. Ficou sem resposta (decisão 4).
- **As seis perguntas da triagem da 0.9** (tela cheia exclusiva, HDR, placas, ligação roubando o foco, anti-cheat,
  Bluetooth) continuam sem resposta. A 1 e a 5 agora importam também para o overlay.

**O overlay no canvas** (linha "Overlay")

- "Overlay — no jogo": o cartão da sala (quem está, quem fala), o selo TRANSMITINDO com o tempo e quantos assistem, as
  notificações embaixo à direita e, ao entrar no jogo, "Ashtar ativo · aperte Alt + X para abrir".
- "Overlay — aberto pelo atalho": o jogo escurece e o overlay pega o mouse e o teclado. Dois cartões: a sala (mudo,
  sair) e a sua transmissão (qualidade, áudio, pausar, parar). O alfinete fixa um cartão no jogo; arrastar pelo título
  muda de lugar. "Esc para voltar ao jogo".
- "Overlay — aberto, sem transmissão": o cartão vira "Transmitir CS2", com a janela do jogo já escolhida, a qualidade,
  o áudio e o cursor.
- "Overlay — entrar numa sala": fora da voz, a lista de salas com quem está em cada e Entrar.
- "Overlay — só quem fala", "aviso de mudo" ("Você está mudo · ninguém está te ouvindo" ao falar mutado), "atalho de
  mudo" (um aviso pequeno no alto que some em 2 s) e "pressionar para falar".
- "Configurações — Overlay": ligar, o atalho (Alt + X), o canto do cartão de voz, todos ou só quem fala, a opacidade,
  o aviso de mudo, as notificações (só menções, mostrar o texto) e a lista de jogos, onde cada um pode ser desligado
  ("útil com anticheat"). O próprio quadro diz: "Aparece por cima de jogos em tela cheia sem bordas. Em tela cheia
  exclusiva ele não aparece."

**No código, o que o overlay reaproveita**

- **A janela dos avisos** (`notifications.rs`, ADR 0022) já é o modelo: uma segunda janela sem borda, transparente,
  sempre no topo, fora da barra de tarefas e fora da captura, com página própria (`notifications.html`, entrada no
  `vite.config.ts`) e capability própria (`capabilities/notifications.json`). O `is_quiet` já pergunta ao Windows se
  há um jogo em tela cheia (`SHQueryUserNotificationState`) e, nesse caso, cala os avisos.
- **O jogo aberto** (`activity/`, ADR 0033): uma thread olha a janela em primeiro plano e os processos, reconhece o
  jogo pelo catálogo e emite `activity:changed`. Já guarda configurações próprias (`activity.json`) e a lista de jogos
  vistos.
- **Os atalhos globais** (`shortcuts/`, ADR 0029): o gancho do teclado só observa (nunca segura a tecla). Os atalhos
  são uma lista fixa em `settings/model/shortcuts.ts` (`ShortcutId`), com os padrões.
- **Fora da captura** (`media/platform/win32/focus.rs`): o `SetWindowDisplayAffinity` com `WDA_EXCLUDEFROMCAPTURE`.
- **Transmitir o jogo pelo cartão** (v0.8): começar a transmissão da janela do jogo com as últimas configurações, sem o
  seletor. O overlay usa o mesmo caminho.

**O resto**

- A lista "v1.0" do roadmap está toda entregue. O roteiro (`docs/testes-rc.md`) tem 44 casos sem anotação, e nenhum
  do Odin nem do overlay. A restauração está escrita no `deploy/server/README.md`, nunca feita.
- O pipeline (`release.yml`): a `dev` publica no beta quando a versão muda; a `main` só promove. Assina com
  `TAURI_SIGNING_PRIVATE_KEY`; o APK sai do `ci-android.yml` com `ANDROID_KEYSTORE_BASE64`.
- 18 ADRs dizem "proposta" (0017, 0022 a 0038). O `README.md` da raiz diz "v0.3.2" e "chat de texto (mockado)".
- O `BACKLOG.md` tem itens da v0.2.2 já resolvidos de outro jeito, sem marcação, e o overlay em "Mais adiante".
- A versão do app fica só no `desktop/package.json` (o `tauri.conf.json` lê dela).

## Progresso

| Etapa | O que | Situação |
|---|---|---|
| 0 | Documentos: arquivar a v0.9, a raiz recebe estes, ADR 0039 | Feito |
| 1 | Pendências: a `0.9.2` no estável, o `backup.sh`, o log; a medição da VPS (decisão 34) | Em andamento: `backup.sh`, log e `medir.sh` feitos; a `0.9.2` no estável e o degrau do PR #50 com o Kid |
| 2 | Servidor: restauração testada, produção revisada, chaves guardadas | Pendente |
| 3 | Overlay: a janela, o modo passivo e quando aparece | Código feito; falta o teste no Windows (M20 a M24) |
| 4 | Overlay: o cartão de voz, os avisos e as notificações | Código feito; falta o teste no Windows (M20 a M24) |
| 5 | Overlay: aberto pelo atalho, a sala e a transmissão | Código feito; falta o teste no Windows (M20 a M24) |
| 6 | Overlay: Configurações › Overlay e a lista de jogos | Código feito; falta o teste no Windows (M20 a M24) |
| 7 | Lançamento da `1.0.0` (overlay) no beta e no estável | Versão e CHANGELOG prontos; falta o merge na `dev` (beta) |
| 8 | Noite de teste com o grupo | Pendente |
| 9 | Correções `1.0.x` até o roteiro passar numa versão só | Pendente |
| 10 | Período de uso (duas semanas) | Pendente |
| 11 | Documentos da 1.0 | Pendente |
| 12 | Fechar a 1.0: a `1.0.x` final no estável | Pendente |
| 13 | Depois da 1.0: rotina, branches e BACKLOG | Pendente |

As Etapas 1 e 2 não dependem do overlay e podem andar ao mesmo tempo que as 3 a 6.

## Decisões

### Combinado (13/12)

- **O overlay entra na 1.0**, para jogos e aplicativos em tela cheia (pedido do Kid).
- **O overlay é uma janela por cima, sem injeção** (escolha do Kid no cartão de decisão): não aparece na tela cheia
  exclusiva de verdade, e não mexe com o anti-cheat.
- **Tudo o que está pendente nas outras conversas e PRs entra no plano** (pedido do Kid).

### Decidido neste plano

**Pendências (parte 1)**

1. **A `0.9.2` vai para o estável antes de tudo** (com o Odin e a tela cheia), por um PR da `dev` para a `main`. Antes,
   conferir no beta a tela cheia com o Ashtar maximizado, três vezes seguidas. Assim o overlay nasce sobre a mesma
   versão que o grupo usa.
2. **O PR #50 fica como está** na `dev`. Quando o Kid disser em qual degrau parou, ou ele basta, ou a causa está na
   rede até a VPS, e isso vira um item para depois da 1.0 (o Odin não é critério, decisão 26).
3. **Do `backup.sh` da branch `2p1ggr` entra só o endpoint inteiro do R2** (aceitar `https://<ID>.r2.cloudflarestorage.com`
   em `R2_ACCOUNT_ID`). O `sync` não entra: com os arquivos em `{prefixo}/files/`, ele apagaria a cópia das fotos,
   dos emojis e dos sons. Se a ideia era o R2 ter só as 14 cópias, o certo é `rclone sync /backups
   r2:{bucket}/{prefixo}/db/`, numa pasta só do banco, e isso muda o caminho da restauração; fica para o Kid decidir
   (notas). Antes de mexer, o Kid confere qual `backup.sh` roda na VPS (`head -20 /root/ashtar/backup.sh`) e se o
   `files/` está no R2.
4. **O `ERROR failed to negotiate the publisher` vira `debug`** quando a sessão da tela já está encerrando (a
   transmissão parou por pedido, fonte fechada ou queda), e continua `ERROR` fora disso. É um filtro no nosso lado,
   no ponto em que o publicador fecha a sala; a biblioteca da LiveKit não muda.
5. **O PC de casa** está fora (Kid, 13/12: tudo roda na VPS). Se a tarefa de backup das 22:30 ainda existir no
   Agendador do Windows, desativar: ela não estraga nada, mas mandaria ao R2 cópias de um banco velho.

**Servidor e chaves (parte 1)**

6. **A restauração é a da decisão 14 da 0.9**, numa cópia: o backup do R2 e a pasta `files/` sobem numa API local, e
   o app de desenvolvimento aponta para ela pelo `VITE_API_URL`. Passa quando membros, histórico, fotos, emojis e sons
   voltam e um anexo sem arquivo aparece como "Arquivo indisponível".
7. **As chaves que não podem se perder ficam fora do GitHub.** Sem a `TAURI_SIGNING_PRIVATE_KEY` e a senha dela,
   nenhuma atualização chega mais a ninguém; sem o keystore do Android, o Transmissor precisa ser desinstalado para
   atualizar. O Kid guarda as duas (e as senhas) num cofre de senhas e confere que a cópia abre. O
   `deploy/server/README.md` ganha a lista "O que guardar fora da VPS", sem os valores: essas duas, o `.env` da VPS e
   os acessos à BorkCloud, ao registro do domínio, ao Cloudflare e ao UptimeRobot.
8. **O que pode parar o Ashtar sem ninguém mexer** vira uma tabela no README do servidor, com as datas: o vencimento
   do domínio, a cobrança da VPS, a cota do R2 e o disco da VPS.

**Overlay: como ele aparece (parte 2)**

9. **Uma janela por cima, sem injeção** (escolha do Kid, 13/12). O overlay é uma terceira janela do Tauri (`overlay`,
   página `overlay.html`), sem borda, transparente, sempre no topo, fora da barra de tarefas, como a dos avisos. Ele não
   entra no processo do jogo, não engancha o DirectX nem lê memória: para o anti-cheat, é uma janela qualquer do
   Windows. Funciona em janela, em tela cheia sem bordas e na "tela cheia" que o Windows 10 e 11 já convertem em sem
   bordas (a maioria dos jogos DirectX 11 e 12 de hoje). Na tela cheia **exclusiva** de verdade ele não aparece, como o
   quadro do canvas já diz.
10. **Fora da captura.** A janela do overlay recebe `WDA_EXCLUDEFROMCAPTURE`: ela nunca aparece na sua transmissão,
    no print, no OBS nem no replay da v1.1. Quem assiste vê só o jogo.
11. **Quando aparece:** a janela em primeiro plano é um jogo reconhecido (ADR 0033) ou **qualquer janela que cubra o
    monitor inteiro** (o retângulo dela igual ao do monitor), menos a área de trabalho, a barra de tarefas e o próprio
    Ashtar. É isso que cobre "aplicativos em tela cheia": um vídeo no navegador, um filme, um emulador. A conferência
    fica numa thread própria do overlay, com um tique de 500 ms só para o primeiro plano, que pergunta à atividade se
    o processo é um jogo (a thread da atividade para quando a chave dela desliga, e o overlay não pode parar junto). O overlay ocupa o monitor dessa janela e some quando o primeiro plano
    muda, quando a janela sai da tela cheia ou quando a chave geral está desligada.
12. **Tela cheia exclusiva detectada não mostra nada.** Se o Windows diz `QUNS_RUNNING_D3D_FULL_SCREEN` (o mesmo
    `SHQueryUserNotificationState` do `is_quiet`), o overlay não abre, para não tirar o jogo da tela cheia nem piscar.
    O jogo aparece na lista das configurações com "Tela cheia exclusiva: o overlay não aparece. Use sem bordas no
    jogo."
13. **Dois modos.** **Passivo** (o normal): a janela deixa o mouse passar (`set_ignore_cursor_events(true)`) e não
    pega o foco (`WS_EX_NOACTIVATE`), então o jogo continua recebendo tudo. **Aberto** (pelo atalho): a janela passa a
    receber o mouse e o teclado, toma o foco e escurece o fundo; o Esc ou o atalho de novo fecham e devolvem o foco à
    janela do jogo, que o Rust guardou ao abrir.
14. **O atalho de abrir** é um atalho global novo, `overlay`, padrão `Alt + \``, que aparece em Configurações ›
    Atalhos e em Configurações › Overlay (mudar num muda no outro, como diz o canvas). Ele só faz algo com o overlay
    visível; fora de um jogo, não faz nada.
15. **Quem manda é a janela principal.** A sessão, a voz (LiveKit) e a transmissão continuam só nela. Ela publica um
    resumo para o overlay sempre que algo muda (`overlay:state`: a sala e quem está, quem fala, o seu mudo e surdo, a
    transmissão e seus números, se está na voz), e o overlay devolve só pedidos (`overlay:action`: mutar, sair, entrar
    numa sala, transmitir, trocar a qualidade, pausar, parar). O overlay não fala com a API nem com a LiveKit, e não
    guarda nada além da posição dos cartões fixados.
16. **Assistir fixado no overlay fica fora da 1.0.** O quadro "Overlay — assistindo por cima do jogo" precisa de uma
    segunda conexão na LiveKit só para assistir (o vídeo não passa de uma janela para outra), uma identidade nova na
    API e o dobro de banda de quem assiste. Vai para o `BACKLOG.md` como o primeiro item depois da 1.0.

**Overlay: o que mostra (parte 2)**

17. **Passivo, por cima do jogo:** o cartão da sala (todos ou só quem fala, no canto escolhido, com o anel de quem
    fala, o mudo e o surdo de cada um), o selo TRANSMITINDO com o tempo e quantos assistem, o aviso "Você está mudo"
    ao falar mutado (o mesmo detector de fala que acende o seu anel), o aviso pequeno do atalho de mudo e de surdo (2
    s, no alto), as notificações embaixo à direita e, ao entrar num jogo pela primeira vez na sessão, "Ashtar ativo ·
    aperte Alt + X para abrir" por 5 s. Fora da voz e sem notificação, o overlay passivo não mostra nada.
18. **As notificações vão para o overlay** quando ele está visível. Hoje o `is_quiet` cala os avisos num jogo em tela
    cheia; com o overlay ligado, a mensagem aparece nele (por padrão só menções e conversas privadas; a mensagem dos
    canais é opção), com quem mandou e onde, e o texto só se a opção estiver ligada. A ligação recebida continua na
    janela dos avisos, que já aparece por cima de tudo.
19. **Aberto:** o cartão da sala com mudo, surdo e sair; fora da voz, a lista de salas com quem está e Entrar; o cartão
    da transmissão com "Transmitir {jogo}" (a janela em primeiro plano, já escolhida, com a qualidade, o áudio e o
    cursor da última vez) ou, transmitindo, a qualidade, o áudio, pausar e parar. O alfinete de cada cartão o fixa no
    modo passivo; arrastar pelo título muda o lugar, guardado por cartão.
20. **Desempenho.** O overlay passivo não pode custar fps ao jogo. A página só redesenha quando o estado muda, sem
    animação contínua (o anel de quem fala muda por classe, não por quadro), e a janela fica escondida quando não há
    nada a mostrar. Critério: o fps médio do jogo com o overlay passivo fica a menos de 3% do fps com ele desligado
    (caso M24), e a memória da janela do overlay fica abaixo de 150 MB.

**Overlay: configurações (parte 2)**

21. **Configurações › Overlay**, como o quadro do canvas: a chave geral (ligada por padrão), o atalho, o canto do
    cartão de voz, todos ou só quem fala, a opacidade dos cartões (40% por padrão), o aviso de mudo, as notificações
    (só menções, mostrar o texto) e a lista de jogos e aplicativos onde o overlay já abriu, cada um com a sua chave. O
    "Adicionar jogo" reaproveita o de Configurações › Atividade. As configurações ficam no Rust, em `overlay.json` na
    pasta de dados, porque é o Rust que decide mostrar; o app lê e grava por comandos, como o `activity.json`.
22. **ADR 0039 — Overlay**, com as decisões 9 a 21.

**O critério da 1.0 (partes 3 e 4)**

23. **Nada novo além do overlay.** O `BACKLOG.md` fica parado até a 1.0 fechar (Etapa 12). Os itens pequenos ("Atualizar agora" sem
    notícia, fechar uma conversa da lista, arrastar da categoria recolhida, o atalho para pausar a transmissão) viram
    uma `1.0.x` depois do período de uso, se o Kid quiser.
24. **A 1.0 sai quando três coisas forem verdade numa versão só:** o roteiro (com os casos do overlay) todo ✅ ou ⚠️
    aceito pelo Kid; a restauração completa (S02) feita; e duas semanas seguidas de uso, com o overlay, sem falha
    bloqueadora aberta. "Ferramenta principal" quer dizer: as noites de jogo, as conversas e as transmissões do grupo
    acontecem no Ashtar, e ninguém precisou abrir o Discord por uma falha do Ashtar. Eram três semanas; viraram duas
    porque o grupo já usa o Ashtar todo dia em dezembro (a noite do The Game Awards teve umas 8 pessoas assistindo
    sem problema, Kid, 13/12), e o que falta provar com o tempo é o overlay.
25. **Falha bloqueadora** é: perder mensagem ou dado; alguém não conseguir entrar; a voz ou a transmissão cair e não
    voltar sozinha; o app travar ou fechar; **o overlay derrubar o fps de um jogo, tirar o jogo da tela cheia ou ser
    acusado por um anti-cheat**. Uma bloqueadora vira correção `1.0.x` na hora, e o período recomeça a contar da
    versão corrigida só se a falha aconteceu na última semana. O que não é bloqueador fica anotado para depois do período.
26. **O Transmissor do Odin 3 não entra no critério.** Ele é do Kid, tem versão própria e não aparece no
    `CHANGELOG.md`. O roteiro ganha o **M19**, marcado "não bloqueia a 1.0"; o ADR 0038 passa a "aceita" quando ele
    passar numa sala e numa ligação.

**Documentos, lançamento e depois (parte 5)**

27. **As branches mergeadas são apagadas** depois de a 1.0 fechar, com a lista conferida pelo Kid: ficam `main` e `dev`. A
    `2p1ggr` só depois da decisão 3; a `feature/0.8`, a `0.2.0`, a `dev-screen-share`, a `teste/release` e as
    `claude/project-thread-*` mergeadas saem.
28. **Os ADRs "proposta" passam a "aceita"**, com a versão em que entraram, depois de conferir o texto contra o código;
    onde o código mudou depois, um adendo curto.
29. **O `README.md` da raiz** vira a porta do projeto: o que é, a versão 1.0, as funcionalidades de verdade (os
    títulos do roadmap, com o overlay), como um membro instala (o `/download`) e os links para o desenvolvimento, o
    servidor e o roadmap. O `ARCHITECTURE.md` ganha a pasta `android/` e as três janelas (principal, avisos, overlay).
30. **O roadmap depois da 1.0:** a v1.0 diz que saiu na `1.0.0`, com o overlay, e o período de uso; a numeração segue a
    mesma (cada fase `1.X.0`, correções `1.X.Y`, partes × 10); a 2.0 fica para uma mudança que quebre o que existe. A
    v1.1 (clipes e replay) continua a próxima; "Assistir fixado no overlay" entra antes dela, como `1.0.x` ou como
    parte da v1.1, a decidir.
31. **O `CHANGELOG.md` da `1.0.0`** abre com "O Ashtar chegou à 1.0" e um agradecimento ao grupo, e conta o overlay
    como qualquer recurso. As `1.0.x` seguem o formato de sempre.
32. **O `MIN_CLIENT_VERSION` não sobe na 1.0** (ADR 0011: só quando o contrato da API muda). O overlay não muda a API.
33. **A rotina depois da 1.0:** um workflow agendado (`audit.yml`, uma vez por mês, só na `main`) roda `cargo audit` e
    `pnpm audit` e abre uma issue quando acha algo; uma vez por mês, o disco da VPS e o último backup no Painel ›
    Servidor; a cada seis meses, uma restauração de teste. O `BACKLOG.md` é refeito em três seções: "Correções
    `1.0.x`", "v1.1" e "Sem versão".

**Medição da VPS (pedido do Kid, 13/12)**

34. **Medir a VPS nas noites cheias.** O `deploy/server/medir.sh` anota a cada 15 s a CPU, a memória e a rede da VPS,
    a CPU e a memória do LiveKit e da API e, pelas métricas do LiveKit (`prometheus.port: 6789`, só no 127.0.0.1),
    as salas, as pessoas, as transmissões e as assinaturas de vídeo (quem assiste). No Ctrl+C, mostra a média e o
    pico de cada coluna. Roda na noite de teste (Etapa 8) e em qualquer noite cheia como a do The Game Awards. O
    número que interessa: quanto de saída e de CPU cada pessoa assistindo custa, para saber o limite da VPS antes da
    v1.1. Feito no PR desta conversa; ligar as métricas exige reiniciar o LiveKit uma vez, sem ninguém na sala.

## Roteiro de testes

O de `docs/testes-rc.md`, com os casos novos:

```text
M19 — Transmitir do Odin 3 numa sala e numa ligação, com a queda e a volta da rede (não bloqueia a 1.0)
M20 — Overlay num jogo sem bordas: cartão da sala, quem fala, aviso de mudo e atalho de mudo
M21 — Overlay aberto pelo atalho: mutar, sair, entrar numa sala e transmitir o jogo sem sair dele
M22 — Overlay num aplicativo em tela cheia (vídeo no navegador) e num segundo monitor
M23 — Tela cheia exclusiva e jogo desligado na lista: o overlay não aparece e o jogo não pisca
M24 — Fps do jogo com e sem o overlay (menos de 3% de diferença), e o overlay fora da transmissão e do print
A24 — Notificações no overlay: menção, conversa privada e ligação recebida durante o jogo
```

Os jogos de teste são os que o grupo joga (o LoL, para o cliente e a partida em janelas separadas; um com anti-cheat
de kernel, como o Valorant, se alguém jogar). O período de uso não tem roteiro: é um diário curto no `NOTES.md`.

## Etapa 0: Documentos

- O `PLAN.md` e o `NOTES.md` da v0.9 vão para `docs/plans/` (`v0.9-release-candidate.md` e `v0.9-notes.md`), com as
  Etapas 9, 12 e 13 marcadas "Continua na v1.0". A raiz recebe estes.
- `docs/roadmap.md`: a v0.9 saiu na `0.9.0` e foi até a `0.9.2`; a v1.0 ganha o overlay e o critério (decisões 24 e
  25). O overlay sai de "Mais adiante" no `BACKLOG.md`.
- `docs/testes-rc.md`: os casos M19 a M24 e A24.
- ADR `0039-overlay.md` (decisão 22).

## Etapa 1: Pendências

- O PR da `dev` para a `main` com a `0.9.2` (decisão 1).
- `backup.sh` com o endpoint inteiro do R2 (decisão 3), depois de o Kid conferir o que roda na VPS.
- O log do fim da transmissão (decisão 4), com um teste do filtro.
- O Kid confirma o degrau do PR #50 (decisão 2).

## Etapa 2: Servidor, restauração, produção e chaves

O que era a Etapa 9 da 0.9, mais as chaves.

- A restauração numa cópia (decisão 6), anotada como S02, e o README corrigido no que estiver errado.
- O S01 e o S03 (`docker compose stop api` e o aviso do UptimeRobot no celular).
- O `api.env` e o `.env` da VPS contra o `.env.example`, e o `MIN_CLIENT_VERSION` vazio.
- As chaves (decisão 7) e a tabela (decisão 8). O consumo da VPS num mês, no README.

**Pronto quando:** S01, S02 e S03 com ✅, e a cópia das chaves conferida pelo Kid.

## Etapa 3: Overlay, a janela e quando aparece

- `overlay.rs` (módulo novo no Rust, irmão de `notifications.rs`): criar a janela escondida no `setup` (decisão 9),
  com `WDA_EXCLUDEFROMCAPTURE` (decisão 10), o modo passivo (decisão 13) e o posicionamento no monitor da janela do
  jogo.
- Na `activity/`: o tique de 500 ms do primeiro plano, a conferência "cobre o monitor inteiro" e a da tela cheia
  exclusiva (decisões 11 e 12), com testes da lógica pura (retângulos, exceções do shell e do Ashtar).
- `overlay.html`, a entrada no `vite.config.ts`, a capability `capabilities/overlay.json` (só ouvir o estado e mandar
  as ações) e a página mínima, com um cartão de teste.
- O comando e o evento que mostram e escondem (`overlay:visible`), e o log `overlay` com o motivo.

**Pronto quando:** num jogo sem bordas e num vídeo em tela cheia no navegador, o cartão de teste aparece por cima, o
mouse passa através dele, o jogo não perde o foco, e ele some ao dar Alt + Tab. Num jogo em tela cheia exclusiva, não
aparece. Na transmissão da tela, ele não sai.

## Etapa 4: Overlay, o cartão de voz, os avisos e as notificações

- A janela principal publica o `overlay:state` (decisão 15) a partir das stores da voz e da transmissão, só quando
  algo muda, e o overlay desenha o modo passivo (decisão 17), com o visual dos quadros "no jogo", "só quem fala",
  "aviso de mudo", "atalho de mudo" e "pressionar para falar".
- As notificações no overlay (decisão 18): o `is_quiet` passa a perguntar primeiro se o overlay está visível.
- O desempenho (decisão 20): sem animação contínua; a medição do M24 numa versão de teste.

## Etapa 5: Overlay, aberto pelo atalho

- O atalho `overlay` (decisão 14) no `shortcuts.ts` e no Rust, com o padrão `Alt + \``.
- Abrir e fechar (decisão 13): guardar a janela do jogo, tomar o foco, escurecer, Esc e o atalho fecham e devolvem o
  foco.
- Os cartões abertos (decisão 19): a sala, as salas para entrar e a transmissão, mandando `overlay:action` para a
  janela principal, que usa os mesmos caminhos dos botões de hoje (inclusive o "Transmitir pelo cartão" da v0.8).
- Fixar e arrastar os cartões, com a posição guardada.

## Etapa 6: Overlay, configurações

- `overlay.json` e os comandos de ler e gravar (decisão 21).
- Configurações › Overlay, com o quadro do canvas, e a lista de jogos e aplicativos com a chave de cada um e o aviso
  da tela cheia exclusiva.

## Etapa 7: Lançamento da `1.0.0`

- `CHANGELOG.md` com a seção `1.0.0` (decisão 31), a versão no `desktop/package.json`. Uma tag `v1.0.0` sai pelo
  pipeline; o `MIN_CLIENT_VERSION` não muda (decisão 32).
- A `feature/1.0` vai para a `dev` (beta). O Kid usa uma ou duas noites de jogo com o overlay; o que aparecer vira
  `1.0.1`…; depois o PR da `dev` para a `main` leva ao estável.

## Etapa 8: Noite de teste com o grupo

O que era a Etapa 12 da 0.9, agora com o overlay.

- Antes: o Kid responde as seis perguntas e faz sozinho os casos de uma pessoa (A02, A03, A13, M23, M24…). Uma
  mensagem ao grupo com a hora e o que cada um precisa ter (o app no estável, um jogo aberto, a RX 7600 para o M15).
- Na noite: os casos de dois e três participantes, e a medição de memória e CPU de quem transmite e de quem assiste
  no começo e depois de três horas, com o overlay ligado. Memória subindo mais de 50% em três horas é falha.
- O `medir.sh` na VPS a noite toda (decisão 34), com o resumo anotado no `NOTES.md`.
- Cada falha vira um item no `NOTES.md`; cada pedido novo, no `BACKLOG.md`.

**Pronto quando:** os 51 casos têm uma linha **Testado**, mesmo que seja ❌ ou "não testado: ninguém tem".

## Etapa 9: Correções `1.0.x`

- Cada falha vira uma correção na `feature/1.0`, pela `dev` e, com o caso refeito, pela `main`. Os outros casos não
  são refeitos, a não ser que a correção mexa no mesmo lugar.

**Pronto quando:** todos os casos ✅ ou ⚠️ aceitos numa versão só, que é a do período de uso.

## Etapa 10: Período de uso

- Duas semanas a partir dessa versão no estável. O `NOTES.md` ganha o diário: uma linha por noite de uso (quem, o
  que fizeram, o que deu errado, e em que jogos o overlay esteve ligado).
- As bloqueadoras seguem a decisão 25; o resto fica anotado para depois.
- Na última semana, o Kid pergunta ao grupo se alguém precisou voltar ao Discord por causa do Ashtar, e o que acharam
  do overlay. A resposta vai no `NOTES.md`.

## Etapa 11: Documentos da 1.0

Pode correr junto da Etapa 10.

- Os ADRs (decisão 28), o `README.md` e o `ARCHITECTURE.md` (decisão 29), o roadmap (decisão 30).
- O `AGENT.md` conferido pelo Kid com o fluxo de hoje (as PRs na `feature/*`, a `dev` e a `main`).

## Etapa 12: Fechar a 1.0

- A `1.0.x` que passou pelo roteiro e pelo período de uso vai para o estável, com os documentos da Etapa 11 (se eles
  não mudarem o app, entram sem versão nova). O roadmap ganha a data em que a 1.0 fechou.

## Etapa 13: Depois da 1.0

- O `audit.yml` e a rotina mensal no README do servidor (decisão 33).
- A limpeza das branches (decisão 27) e o `BACKLOG.md` refeito (decisão 33). A v1.1 ganha o plano numa conversa
  própria.

## Riscos e cuidados

- **O overlay tira o foco do jogo quando abre.** Alguns jogos pausam ou baixam o fps ao perder o foco; os em tela
  cheia exclusiva minimizam (por isso a decisão 12). O modo passivo nunca pega o foco. Se um jogo do grupo se der mal
  ao abrir, a chave dele na lista resolve, e isso fica anotado no ADR.
- **Anti-cheat.** Sem injeção o risco é baixo, mas uma janela transparente sempre no topo sobre o jogo é o que alguns
  cheats de "ESP" também fazem. O teste com um jogo de anti-cheat de kernel (M21) vem antes do estável, com uma conta
  que o dono aceite arriscar; se algum reclamar, o jogo entra desligado por padrão na lista.
- **Fps.** Uma janela transparente por cima obriga o Windows a compor; num jogo em "tela cheia" convertida, isso pode
  tirar o jogo do modo de apresentação direta. É o que o M24 mede. Se custar mais que 3%, o overlay passivo some
  quando não há nada a mostrar (já é a decisão 20) e só aparece com fala ou notificação.
- **Duas janelas com estado.** O overlay nunca decide nada sozinho (decisão 15); se o estado não chegar, ele mostra
  o último e some em 10 s.
- **O `sync` do backup** apagaria a cópia dos arquivos (decisão 3). Conferir o script da VPS antes de qualquer mudança.
- **O período de uso pode não acabar.** Só uma bloqueadora da última semana zera a contagem.
- **A chave do updater perdida não tem conserto** (decisão 7). Conferir a cópia antes da `1.0.0`.
- **A tentação de pôr "só mais uma coisa".** Pedido novo vai para o `BACKLOG.md` (decisão 23).
