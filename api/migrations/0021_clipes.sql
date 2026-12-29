-- no-transaction
-- Os clipes das transmissões (ADR 0040, v1.1): o tipo de arquivo `clip`, a tabela dos pedidos, as
-- duas permissões novas e o canal #clipes.
--
-- Como na 0019, a tabela `files` é recriada para o `CHECK` aceitar o tipo novo, fora da transação
-- do sqlx e com as chaves estrangeiras desligadas durante a troca. O gatilho da busca sai antes e
-- volta igual depois.

PRAGMA foreign_keys = OFF;

BEGIN;

CREATE TABLE files_v11 (
    id           TEXT    PRIMARY KEY,
    uploader_id  TEXT    NOT NULL REFERENCES users (id),
    kind         TEXT    NOT NULL CHECK (kind IN ('avatar', 'attachment', 'preview', 'emoji', 'sound', 'clip')),
    name         TEXT    NOT NULL CHECK (length(name) BETWEEN 1 AND 255),
    mime         TEXT    NOT NULL,
    size         INTEGER NOT NULL,
    width        INTEGER,
    height       INTEGER,
    duration_ms  INTEGER,
    thumbnail_id TEXT    REFERENCES files (id),
    created_at   INTEGER NOT NULL,
    used_at      INTEGER
);

INSERT INTO files_v11 (id, uploader_id, kind, name, mime, size, width, height, duration_ms,
                       thumbnail_id, created_at, used_at)
SELECT id, uploader_id, kind, name, mime, size, width, height, duration_ms, thumbnail_id,
       created_at, used_at
FROM files;

DROP TRIGGER messages_fts_file;
DROP TABLE files;
ALTER TABLE files_v11 RENAME TO files;

CREATE TRIGGER messages_fts_file AFTER INSERT ON message_files
BEGIN
    UPDATE messages_fts
    SET names = trim(names || ' ' || coalesce((SELECT name FROM files WHERE id = new.file_id), ''))
    WHERE message_id = new.message_id;
END;

CREATE INDEX files_unused ON files (created_at) WHERE used_at IS NULL;
CREATE INDEX files_by_thumbnail ON files (thumbnail_id) WHERE thumbnail_id IS NOT NULL;

-- Um pedido de clipe. Quem clipa pede (`requested`); quem transmite corta e começa a enviar
-- (`uploading`); com o arquivo no R2 e a mensagem no #clipes, `ready`; o que der errado, `failed`,
-- com o motivo. O `file_id` não tem chave estrangeira de propósito: apagar a mensagem solta o
-- arquivo como qualquer anexo, e a limpeza acha aqui o objeto do R2 que ficou sem arquivo.
CREATE TABLE clips (
    id           TEXT    PRIMARY KEY,
    clipper_id   TEXT    NOT NULL REFERENCES users (id),
    streamer_id  TEXT    NOT NULL REFERENCES users (id),
    room         TEXT    NOT NULL,
    seconds      INTEGER NOT NULL CHECK (seconds BETWEEN 5 AND 120),
    status       TEXT    NOT NULL CHECK (status IN ('requested', 'uploading', 'ready', 'failed')),
    -- O nome do objeto no bucket dos clipes (`clips/<id>.mp4`), desde o `uploading`.
    object_key   TEXT,
    file_id      TEXT,
    message_id   TEXT,
    -- O tamanho no R2, desde o `ready`: soma no espaço dos clipes até o objeto sair.
    size         INTEGER,
    reason       TEXT    CHECK (reason IS NULL OR length(reason) <= 200),
    requested_at INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    -- Quando o objeto saiu do R2 (a mensagem foi apagada, ou o clipe falhou no meio do envio).
    removed_at   INTEGER
);

CREATE INDEX clips_by_clipper ON clips (clipper_id, requested_at);
CREATE INDEX clips_open ON clips (status, updated_at) WHERE status IN ('requested', 'uploading');
CREATE INDEX clips_stored ON clips (file_id) WHERE object_key IS NOT NULL AND removed_at IS NULL;

-- "Clipar transmissões" vem ligada para todo mundo, como a "Enviar sons": quem já está no grupo
-- recebe aqui; quem entrar, no convite.
INSERT OR IGNORE INTO user_permissions (user_id, permission, granted_at)
SELECT id, 'clipes.criar', CAST(strftime('%s', 'now') AS INTEGER) FROM users
WHERE removed_at IS NULL AND is_owner = 0;

-- O canal dos clipes, de texto, na categoria do #geral e no fim dela. O id é fixo: é assim que a
-- API o acha. A lista de canais muda de versão (ADR 0016).
INSERT OR IGNORE INTO channels (id, kind, name, topic, category_id, position, created_at)
SELECT 'clipes', 'text', 'clipes', 'Os clipes das transmissões',
       (SELECT category_id FROM channels WHERE id = 'geral'),
       coalesce((SELECT max(position) + 1 FROM channels
                 WHERE kind <> 'dm'
                   AND category_id IS (SELECT category_id FROM channels WHERE id = 'geral')), 0),
       CAST(strftime('%s', 'now') AS INTEGER);

UPDATE channel_layout SET version = version + 1 WHERE id = 1;

COMMIT;

PRAGMA foreign_keys = ON;
