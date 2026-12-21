/**
 * Publicar o trecho escolhido no editor (emenda da ADR 0040): o Rust corta o rascunho sem
 * recodificar (baixa só o trecho), a capa sai do quadro do início, a API dá o link do R2, o Rust
 * envia e a API posta no #clipes em nome de quem clipou. O rascunho só sai do servidor no fim; se
 * algo falhar no meio, dá para tentar de novo.
 */
import {
	type Clip,
	getClipDraft,
	publishClip,
	startClipPublish,
	uploadFile,
} from "@/lib/api";
import { clipDiscard, clipTrim, clipUpload } from "@/lib/tauri/commands";
import type { Selection } from "./model/clip";

/** Em que passo a publicação está, para o botão. */
export type PublishStep = "cutting" | "sending" | "posting";

/** A largura da capa, como a do clipe pelo app de quem transmite. */
const COVER_WIDTH = 640;

/** O quadro em `seconds` de `video`, em JPEG. `null` se não deu (o vídeo não carregou). */
export async function frameOf(
	video: HTMLVideoElement,
	seconds: number,
): Promise<Blob | null> {
	try {
		if (Math.abs(video.currentTime - seconds) > 0.05) {
			await new Promise<void>((resolve, reject) => {
				const done = () => {
					video.removeEventListener("seeked", done);
					video.removeEventListener("error", fail);
					resolve();
				};
				const fail = () => {
					video.removeEventListener("seeked", done);
					reject(new Error("o vídeo não pulou"));
				};
				video.addEventListener("seeked", done);
				video.addEventListener("error", fail);
				video.currentTime = seconds;
			});
		}
		const width = Math.min(COVER_WIDTH, video.videoWidth);
		if (width === 0) return null;
		const height = Math.round((video.videoHeight * width) / video.videoWidth);
		const canvas = document.createElement("canvas");
		canvas.width = width;
		canvas.height = height;
		canvas.getContext("2d")?.drawImage(video, 0, 0, width, height);
		return await new Promise((resolve) =>
			canvas.toBlob((blob) => resolve(blob), "image/jpeg", 0.85),
		);
	} catch {
		// Sem CORS ou sem quadro: o clipe vai sem capa.
		return null;
	}
}

async function uploadCover(cover: Blob | null): Promise<string | undefined> {
	if (!cover) return undefined;
	try {
		const file = await uploadFile(cover, {
			kind: "attachment",
			name: "capa-do-clipe.jpg",
		});
		return file.id;
	} catch {
		return undefined;
	}
}

export interface PublishInput {
	clip: Clip;
	selection: Selection;
	title: string;
	/** A capa, já tirada do vídeo do editor. */
	cover: Blob | null;
	onStep?: (step: PublishStep) => void;
}

export async function publishDraft({
	clip,
	selection,
	title,
	cover,
	onStep,
}: PublishInput): Promise<Clip> {
	onStep?.("cutting");
	// Um link novo: o do editor pode estar perto de vencer.
	const link = await getClipDraft(clip.id);
	const cut = await clipTrim(link.url, selection.start, selection.end);
	try {
		const thumbnail = await uploadCover(cover);
		const upload = await startClipPublish(clip.id);
		if (cut.size > upload.max_bytes) {
			throw new Error(
				"O trecho ficou grande demais (o limite é 250 MB). Escolha um trecho menor.",
			);
		}
		onStep?.("sending");
		await clipUpload(cut.path, upload.url);
		onStep?.("posting");
		const trimmed = title.trim();
		return await publishClip(clip.id, {
			width: cut.width,
			height: cut.height,
			duration_ms: cut.durationMs,
			thumbnail,
			...(trimmed ? { title: trimmed } : {}),
		});
	} finally {
		// O `clipUpload` já apaga; aqui é para quando ele nem chegou a rodar.
		await clipDiscard(cut.path).catch(() => {});
	}
}
