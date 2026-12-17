/**
 * Os clipes das transmissões (ADR 0040). Quem clipa pede (`createClip`); o app de quem transmite
 * corta, pede o link de envio (`startClipUpload`), manda o MP4 direto para o R2 pelo Rust e avisa
 * que terminou (`finishClip`) ou que deu errado (`failClip`).
 */
import { apiJson, jsonRequest } from "../client";
import type {
	Clip,
	ClipReady,
	ClipUpload,
	CreateClipRequest,
	FailClipRequest,
} from "../generated";

const path = (id: string) => `/api/clips/${encodeURIComponent(id)}`;

/**
 * `POST /api/clips`: pede o clipe dos últimos `seconds` da transmissão de `streamer_id`. Recusa
 * com `forbidden` (sem a permissão ou fora da sala), `too_many_clips`, `clips_full` ou `clips_off`.
 */
export function createClip(request: CreateClipRequest): Promise<Clip> {
	return apiJson<Clip>("/api/clips", jsonRequest("POST", request));
}

/** `GET /api/clips/{id}`. */
export function getClip(id: string): Promise<Clip> {
	return apiJson<Clip>(path(id));
}

/** `POST /api/clips/{id}/upload`: o link do R2 para o `PUT` do MP4 (só quem transmite). */
export function startClipUpload(id: string): Promise<ClipUpload> {
	return apiJson<ClipUpload>(`${path(id)}/upload`, jsonRequest("POST", {}));
}

/** `POST /api/clips/{id}/ready`: o MP4 subiu; a API confere e posta no #clipes. */
export function finishClip(id: string, ready: ClipReady): Promise<Clip> {
	return apiJson<Clip>(`${path(id)}/ready`, jsonRequest("POST", ready));
}

/** `POST /api/clips/{id}/fail`: o corte ou o envio deu errado. */
export function failClip(id: string, request: FailClipRequest): Promise<Clip> {
	return apiJson<Clip>(`${path(id)}/fail`, jsonRequest("POST", request));
}
