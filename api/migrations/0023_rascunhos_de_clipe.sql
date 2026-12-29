-- no-transaction
-- O editor de clipes (ADR 0040, emenda de 20/12): o clipe chega primeiro como um rascunho só de
-- quem clipou, numa pasta do servidor (não no R2); quem clipou escolhe o trecho no editor e
-- publica, e só o trecho vai para o R2 e para o #clipes.
--
-- A tabela é recriada para o `CHECK` do status aceitar os estados novos: `draft` (o rascunho
-- chegou), `publishing` (quem clipou está enviando o trecho) e `discarded` (descartado, ou passou
-- das 24 horas). Nada aponta para `clips`, então a troca é direta.

PRAGMA foreign_keys = OFF;

BEGIN;

CREATE TABLE clips_v23 (
    id           TEXT    PRIMARY KEY,
    clipper_id   TEXT    NOT NULL REFERENCES users (id),
    streamer_id  TEXT    NOT NULL REFERENCES users (id),
    device_id    TEXT,
    room         TEXT    NOT NULL,
    seconds      INTEGER NOT NULL CHECK (seconds BETWEEN 5 AND 120),
    status       TEXT    NOT NULL CHECK (status IN ('requested', 'uploading', 'draft', 'publishing',
                                                    'ready', 'failed', 'discarded')),
    -- O rascunho na pasta do servidor (`drafts/<id>.mp4`), enquanto existe.
    draft_key    TEXT,
    -- Até quando o rascunho espera quem clipou (24 horas depois de chegar).
    draft_until  INTEGER,
    -- As medidas do rascunho, que quem transmite manda, e a capa dele (um anexo de quem transmite).
    draft_width  INTEGER,
    draft_height INTEGER,
    draft_ms     INTEGER,
    draft_cover  TEXT,
    title        TEXT    CHECK (title IS NULL OR length(title) <= 100),
    object_key   TEXT,
    file_id      TEXT,
    message_id   TEXT,
    size         INTEGER,
    reason       TEXT    CHECK (reason IS NULL OR length(reason) <= 200),
    requested_at INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    removed_at   INTEGER
);

INSERT INTO clips_v23 (id, clipper_id, streamer_id, device_id, room, seconds, status, object_key,
                       file_id, message_id, size, reason, requested_at, updated_at, removed_at)
SELECT id, clipper_id, streamer_id, device_id, room, seconds, status, object_key, file_id,
       message_id, size, reason, requested_at, updated_at, removed_at
FROM clips;

DROP TABLE clips;
ALTER TABLE clips_v23 RENAME TO clips;

CREATE INDEX clips_by_clipper ON clips (clipper_id, requested_at);
CREATE INDEX clips_open ON clips (status, updated_at)
    WHERE status IN ('requested', 'uploading', 'draft', 'publishing');
CREATE INDEX clips_stored ON clips (file_id) WHERE object_key IS NOT NULL AND removed_at IS NULL;
CREATE INDEX clips_for_device ON clips (device_id, status) WHERE device_id IS NOT NULL;
CREATE INDEX clips_drafts ON clips (draft_key) WHERE draft_key IS NOT NULL;

COMMIT;

PRAGMA foreign_keys = ON;
