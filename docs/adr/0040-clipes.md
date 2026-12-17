# 0040 — Clipes das transmissões

- **Status:** proposta (passa a aceita quando os casos M25 a M28 passarem na noite de teste da 1.1)
- **Data:** 2026-12

## Contexto

O roadmap sempre teve a 1.1 como "Clipes e replay". Em 17/12 o Kid tirou o replay ("vamos fazer apenas os clipes") e
decidiu: os clipes vão para o R2 "por enquanto", clipar é uma permissão que todo mundo tem, e o clipe mostra quem
clipou. O plano está em `docs/plans/v1.1-clipes-e-linux.md` (decisões 1 a 21).

O roadmap previa gravar o clipe no PC de quem assiste. Mas o publicador nativo manda H.264 de hardware com uma camada
só, e o SFU não guarda nada: quem assiste teria que recodificar ou guardar a trilha recebida, que muda com a rede. Quem
transmite já tem o H.264 pronto no `Fanout` (ADR 0018), nos bytes que saíram.

## Decisão

**O clipe é gravado no PC de quem transmite** (recomendação aceita no cartão de 17/12).

**O buffer** (`media/clips/`): um `PacketSink` a mais no `Fanout` do `start_native` guarda os últimos 2 min do H.264
em disco, na pasta temporária, em pedaços de keyframe a keyframe; o índice de cada frame fica na memória. O áudio da
transmissão passa por um `AudioTee` antes da LiveKit e fica num anel em memória (16 bits, uns 23 MB), com o relógio do
sistema, o mesmo do horário dos frames. Só com o encoder de hardware: o plano B não tem H.264 no app.

**O GOP cai de 30 s para 4 s**, para o clipe começar no máximo 4 s antes do pedido.

**O corte** (`clip_cut`): os frames desde o keyframe de antes do começo pedido, o áudio do mesmo trecho em AAC pelo
encoder do próprio Windows (Media Foundation; sem ele, o clipe sai sem som) e o MP4 montado com o crate `mp4`, sem
recodificar o vídeo. A capa é a imagem atual da fonte, como o print.

**O caminho:** quem clipa faz `POST /api/clips`; a API confere a permissão, a sala, os limites e o espaço e manda
`clip.requested` para quem transmite. O app de quem transmite pede o link assinado do R2, corta, sobe a capa como
anexo, manda o MP4 direto para o R2 pelo Rust (`clip_upload`, a 2 MB/s, sem passar pela VPS) e confirma; a API confere
o tamanho no R2 e cria a mensagem no #clipes em nome de quem clipou ("Clipe da transmissão de @Fulano"). Falhas e
prazos (30 s para responder, 10 min para enviar) viram `clip.updated` com o motivo.

**O armazenamento:** um bucket só dos clipes no R2, com o teto `CLIPS_MAX_BYTES` (9 GB). Cheio, o clipe novo é recusado
e o dono é avisado uma vez por dia; nada é apagado sozinho. Ver e baixar usam um link assinado do R2: a VPS não gasta
banda com os clipes. Em desenvolvimento, sem o R2, a API guarda os clipes numa pasta (`clips-dev/`, fora do git) e
serve os links ela mesma, com um token aleatório que vence; o app aceita esses links `http` só se forem da API do
build.

**As permissões:** "Clipar transmissões" para todo mundo (migração e convite) e "Gerenciar clipes" (apagar os clipes
dos outros no #clipes) só para o dono.

## Consequências

- Quem transmite gasta disco (uns 120 MB) e, ao clipar, upload: com upload fraco, o envio e a transmissão dividem a
  banda mesmo com o limite.
- Quem transmite com uma versão antiga não responde, e o clipe falha em 30 s com o aviso.
- A transmissão do aparelho (ADR 0038) não tem clipe: o botão não aparece nela.
- O AAC do Media Foundation só é testado no Windows (CI e noite de teste).
- O GOP de 4 s pode custar nitidez no mesmo bitrate: conferir no M25.
