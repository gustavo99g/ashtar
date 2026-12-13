# NOTES — pendências da v1.0 (Primeira versão estável)

Lista de verificação da fase descrita no [`PLAN.md`](PLAN.md), com os pedidos, as perguntas e as decisões do Kid. As
notas da v0.9 estão em [`docs/plans/v0.9-notes.md`](docs/plans/v0.9-notes.md).

Base: a `dev` com a `0.9.2` e o PR #50 (`2b4c87d`). A `main` está na `0.9.0` (PR #47).

## Pedidos do Kid (13/12)

- [ ] **Overlay na 1.0**, para jogos e aplicativos em tela cheia. Janela por cima, sem injeção (escolhido no cartão,
      13/12): na tela cheia exclusiva de verdade ele não aparece. Desenho: linha "Overlay" do canvas. Plano: decisões
      9 a 22, Etapas 3 a 7.
- [ ] **Tudo o que está pendente nas outras conversas e PRs.** Levantado em 13/12 (abaixo e em "O que já existe" do
      plano). Nenhuma PR está aberta: as 14 que as conversas abriram estão mergeadas (a #13 foi fechada e substituída
      pela #18).

## Pendências das outras conversas (Etapa 1)

- [ ] **A `0.9.2` no estável** (com o Odin e as duas correções da tela cheia): PR da `dev` para a `main` (decisão 1).
      Antes, a tela cheia com o Ashtar maximizado, três vezes seguidas, no beta.
- [ ] **O degrau do PR #50** (conversa do Odin, 30/11): quando a tela do Odin ficou preta no beta, a recuperação
      parou em qual degrau (publicar de novo, reconectar do zero ou o toque para transmitir de novo)?
- [x] **O `backup.sh` da branch `claude/project-thread-2p1ggr`** (18/11, nunca mergeado): entrou só o endpoint
      inteiro do R2 (aceita o ID ou `https://<ID>.r2.cloudflarestorage.com`); o `rclone sync` não entrou, porque
      apagaria a pasta `files/` do R2 (decisão 3).
- [ ] **Na VPS:** qual `backup.sh` roda hoje (`head -20 /root/ashtar/backup.sh`) e se o `files/` está no R2. Se for o
      da `2p1ggr`, trocar pelo da `dev` depois do merge. E o R2 deve guardar só as 14 cópias do banco (um `sync` para
      uma pasta `db/`), ou pode acumular como hoje?
- [x] **O `ERROR failed to negotiate the publisher`** no fim de toda transmissão (conversa da 0.8, 25/11, oferta sem
      resposta): some do log por 5 s depois de a `:screen` sair (`logging/quiet.rs`, decisão 4). Fora disso continua
      `ERROR`. Conferir no log da noite de teste que ele não aparece mais no fim.
- [x] **O PC de casa** (conversa da VPS, 18/11): resolvido. Kid (13/12): tudo roda na VPS. Se a tarefa de backup das
      22:30 ainda existir no Agendador do Windows, só desativar; não bloqueia nada.
- [ ] **O teste de restauração** pedido na mesma conversa: vira a Etapa 2 (S02).
- Fora da 1.0, só registrado: as ideias do documento "Ashtar: ideias de novas funcionalidades" (reações flutuantes,
  apontador, bot de música, YouTube junto, zoom na transmissão…) não são pendências, são ideias sem decisão.

## Perguntas ao Kid

- [x] **Duas semanas de uso com o overlay** (decisão 24): aceito pelo Kid em 13/12.
- [ ] **O Odin 3 fora do critério da 1.0** (decisão 26), com o caso M19 que não bloqueia. Concorda?
- [x] **Assistir fixado no overlay** (o quadro "Overlay — assistindo por cima do jogo") fica para depois da 1.0
      (decisão 16), porque precisa de uma segunda conexão na LiveKit. Kid concordou em 13/12; segue no BACKLOG.
- [x] **O atalho:** `Alt + X` por padrão no lugar do `Alt + \`` do canvas (Kid, 13/12: no ABNT2 a crase é
      tecla morta, e `Alt + Z` já é o overlay da AMD e da NVIDIA).
- [ ] **As chaves** (decisão 7): a `TAURI_SIGNING_PRIVATE_KEY`, a senha dela e o keystore do Android existem fora do
      GitHub? Se só estão nos segredos do repositório, não dá para ler de volta; uma chave nova do updater obriga
      todo mundo a reinstalar uma vez.
- [ ] **Datas** para a tabela da decisão 8: o vencimento do domínio, a cobrança da VPS e se o R2 está no plano
      gratuito.
- [ ] **A noite de teste:** qual dia e quem vem (pelo menos três PCs; o amigo da RX 7600 para o M15). Quais jogos o
      grupo joga, e algum tem anti-cheat de kernel (Valorant, Faceit)? É neles que o overlay é testado.
- [ ] **As seis perguntas da triagem da 0.9**, ainda sem resposta:
      1. Alguém já transmitiu um jogo em tela cheia exclusiva (não a janela sem borda)? (M12; agora também M23)
      2. Alguém tem monitor HDR, ou transmite de notebook com duas placas? (M03)
      3. Quais placas o grupo tem, e todas já transmitiram (NVIDIA, Intel, AMD)? (M15)
      4. A ligação tocando com um jogo em tela cheia já roubou o foco do jogo? (A17)
      5. Algum anti-cheat (Vanguard, EAC, BattlEye) já reclamou do Ashtar? (M10; agora também M21)
      6. Alguém usa fone Bluetooth na chamada, e ele já ficou trocando de dispositivo? (M02)
- [ ] **As branches para apagar** depois de a 1.0 fechar (decisão 27). A lista sai na Etapa 13; nada é apagado antes de
      você confirmar.

## Do uso real (13/12)

- Kid: o grupo está usando bastante em dezembro. Na noite do The Game Awards, umas 8 pessoas assistiram a mesma
  transmissão e "foi de boa". Conta como prova para M05 e M08 (várias pessoas assistindo) e para o servidor aguentar
  o pico; anotar no roteiro como ⚠️ "visto no uso, 0.9.x", com o caso refeito só se a noite de teste achar algo.

## Medição da VPS (decisão 34)

- [x] `deploy/server/medir.sh` e as métricas do LiveKit no `livekit.yaml.template` (PR desta conversa, 13/12).
- [ ] Na VPS, uma vez, sem ninguém numa sala: copiar o `deploy/server/`, `./setup.sh`, `docker compose up -d livekit`
      e conferir o `curl -s 127.0.0.1:6789/metrics` (README do servidor, "Medir uma noite cheia").
- [ ] Rodar numa noite cheia e anotar aqui: pico de `assinaturas_video`, `rede_saida_mbps` e `cpu_vps_pct` na mesma
      hora.

## Herdado da 0.9

- [ ] **Etapa 9 da 0.9** (restauração testada e produção revisada) → Etapa 2 daqui.
- [ ] **Etapa 12 da 0.9** (noite de teste) → Etapa 8 daqui. O `docs/testes-rc.md` não tem nenhum caso anotado.
- [ ] **Etapa 13 da 0.9** (correções e o estável) → Etapa 9 daqui.
- [ ] **O `tauri-plugin-updater` 2.14** (Etapa 10 da 0.9): conferir o auto-update de verdade na promoção da `0.9.2`
      (A12).

## Overlay (Etapas 3 a 7)

O código está no PR #51 (13/12). Cada item fica aberto até passar no Windows, no caso do roteiro entre parênteses.

- [ ] A janela, fora da captura, passiva, no monitor do jogo (decisões 9, 10 e 13). (M20, M24)
- [ ] Quando aparece: jogo reconhecido ou janela que cobre o monitor; tela cheia exclusiva não (decisões 11 e 12).
      (M22, M23)
      Kid, 13/12: num vídeo do YouTube em tela cheia (aplicativo em tela cheia) funcionou e ele gostou do resultado;
      faltam o jogo e a tela cheia exclusiva.
- [ ] O cartão da sala, o selo da transmissão, o aviso de mudo, o aviso do atalho, a dica de entrada (decisão 17).
      (M20)
- [ ] As notificações no overlay (decisão 18). (A24)
- [ ] Aberto pelo atalho: a sala, as salas para entrar, a transmissão, fixar e arrastar (decisões 14 e 19). Conferir
      que o Windows dá o foco ao overlay aberto com o jogo na frente, e que o Esc devolve o foco ao jogo. (M21)
- [ ] Configurações › Overlay e a lista de jogos e aplicativos (decisão 21).
- [ ] Desempenho: menos de 3% de fps e menos de 150 MB (decisão 20, M24).
- [x] ADR 0039.
- O que o código decidiu além do plano: os quatro cantos do quadro (embaixo à direita, as notificações sobem por cima
  do cartão); "só quem fala" vira pílulas e some com todo mundo quieto; o Transmitir do overlay leva a qualidade, o
  áudio e o cursor marcados no painel (sem o Trocar do quadro: trocar a fonte é pelo app); o painel da transmissão
  não tem a prévia da imagem nem a taxa real (mostra o título e o preset); a chave "Também em aplicativos em tela cheia" (ligada por
  padrão) deixa o overlay só nos jogos; no passivo o cartão de notificação não é clicável (o mouse passa), só aberto;
  o cartão da transmissão fixado mostra o selo no passivo.

## Revisão para a 1.0 (Etapas 2 e 11)

- [ ] S01, S02 e S03 com ✅ no roteiro.
- [ ] `api.env` e `.env` da VPS conferidos contra o `.env.example`; `MIN_CLIENT_VERSION` vazio (decisão 32).
- [ ] A cópia das chaves conferida e a lista "O que guardar fora da VPS" no README do servidor (decisão 7).
- [ ] A tabela "O que pode parar o Ashtar" com as datas (decisão 8). O consumo da VPS num mês.
- [ ] Os 18 ADRs "proposta" (0017, 0022 a 0038) passados a "aceita" (decisão 28).
- [ ] `README.md` refeito; `ARCHITECTURE.md` com o `android/` e as três janelas (decisão 29).
- [ ] `docs/roadmap.md` depois da 1.0 (decisão 30). `AGENT.md` conferido pelo Kid.

## Noite de teste (Etapa 8)

Anotar aqui cada falha, com o caso, a versão e o que aconteceu. Medição da noite:

| Quem | Papel | Memória no início | Memória com 3 h | CPU média | Fps do jogo sem / com overlay |
|---|---|---|---|---|---|
| | transmite | | | | |
| | assiste | | | | |

## Período de uso (Etapa 10)

Começa em: ___ (versão `0.9.___`). Uma linha por noite: data, quem, o que fizeram, o que deu errado, jogos com o
overlay.

- 

## Decisões do Kid

- 13/12: o overlay sai como a `1.0.0`; as correções do teste e do período de uso são `1.0.x`.
- 13/12: o período de uso são duas semanas com o overlay.
- 13/12: o overlay entra na 1.0, para jogos e aplicativos em tela cheia.
- 13/12: o overlay é uma janela por cima, sem injeção no jogo.
- 13/12: o plano pega tudo o que está pendente nas outras conversas e PRs.
