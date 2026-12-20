-- Os clipes da transmissão de um aparelho (ADR 0040, emenda da v1.1): o Odin grava os últimos
-- minutos como o PC, e o pedido diz de qual tela é. `NULL` é a tela do computador de quem
-- transmite, como na 0021. Sem chave estrangeira: desparear o aparelho não apaga o histórico.
ALTER TABLE clips ADD COLUMN device_id TEXT;

CREATE INDEX clips_for_device ON clips (device_id, status) WHERE device_id IS NOT NULL;
