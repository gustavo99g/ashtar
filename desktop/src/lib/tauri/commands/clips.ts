/** Os clipes da transmissão (ADR 0040): o corte e o envio, no Rust (`commands/clips.rs`). */
import { call } from "./core";

/** O clipe cortado, com o que o `POST /api/clips/{id}/ready` pede. */
export interface ClipCutDone {
	/** O MP4 numa pasta temporária, para o `clipUpload`. */
	path: string;
	size: number;
	width: number;
	height: number;
	durationMs: number;
	/** A capa, um JPEG em base64, ou `null` se a fonte não mandou imagem. */
	cover: string | null;
}

/** Corta os últimos `seconds` da própria transmissão. */
export function clipCut(seconds: number) {
	return call<ClipCutDone>("clip_cut", { seconds });
}

/** O trecho que quem clipou escolheu no editor, com o que o `POST /api/clips/{id}/publish` pede. */
export interface ClipTrimDone {
	/** O MP4 numa pasta temporária, para o `clipUpload`. */
	path: string;
	size: number;
	width: number;
	height: number;
	durationMs: number;
}

/**
 * Corta `startMs..endMs` do rascunho em `url` sem recodificar: baixa só o trecho, começa no
 * keyframe de antes e marca o início exato na lista de edição do MP4.
 */
export function clipTrim(url: string, startMs: number, endMs: number) {
	return call<ClipTrimDone>("clip_trim", {
		url,
		startMs: Math.round(startMs),
		endMs: Math.round(endMs),
	});
}

/** Manda o MP4 cortado para o link de envio (a 2 MB/s) e apaga o arquivo, dê certo ou não. */
export function clipUpload(path: string, url: string) {
	return call<void>("clip_upload", { path, url });
}

/** Apaga um clipe cortado que não vai subir. */
export function clipDiscard(path: string) {
	return call<void>("clip_discard", { path });
}
