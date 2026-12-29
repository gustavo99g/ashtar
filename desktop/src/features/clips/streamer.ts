/**
 * O lado de quem transmite (ADR 0040, decisões 9 a 11): a API manda o `clip.requested`, e o app
 * pede o link do R2, corta o trecho no Rust, sobe a capa como um anexo comum, manda o MP4 direto
 * para o R2 e avisa a API. Qualquer falha vira o `POST /fail`, com o motivo para quem clipou.
 *
 * Um clipe por vez: dois pedidos juntos esperam na fila, para não cortar e subir dois arquivos
 * grandes ao mesmo tempo no meio da transmissão.
 */
import {
	type Clip,
	failClip,
	finishClip,
	startClipUpload,
	uploadFile,
} from "@/lib/api";
import { clipCut, clipDiscard, clipUpload } from "@/lib/tauri/commands";
import { base64Blob, failureReason } from "./model/clip";

let queue: Promise<void> = Promise.resolve();

/** Põe o clipe na fila. Devolve quando ele terminar (para os testes). */
export function produceClip(clip: Clip): Promise<void> {
	queue = queue.then(() => produce(clip));
	return queue;
}

/** A capa: o JPEG que o Rust tirou da fonte, como anexo. `undefined` se não deu. */
async function uploadCover(cover: string | null): Promise<string | undefined> {
	if (!cover) return undefined;
	try {
		const file = await uploadFile(base64Blob(cover, "image/jpeg"), {
			kind: "attachment",
			name: "capa-do-clipe.jpg",
		});
		return file.id;
	} catch {
		return undefined;
	}
}

async function produce(clip: Clip): Promise<void> {
	try {
		// O link primeiro: a API dá 30 s para quem transmite responder ao pedido.
		const upload = await startClipUpload(clip.id);
		const cut = await clipCut(clip.seconds);
		if (cut.size > upload.max_bytes) {
			await clipDiscard(cut.path).catch(() => {});
			throw new Error("O clipe ficou grande demais.");
		}
		const thumbnail = await uploadCover(cut.cover);
		await clipUpload(cut.path, upload.url);
		await finishClip(clip.id, {
			width: cut.width,
			height: cut.height,
			duration_ms: cut.durationMs,
			thumbnail,
		});
	} catch (error) {
		await failClip(clip.id, { reason: failureReason(error) }).catch(() => {});
	}
}
