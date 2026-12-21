/**
 * Os clipes das transmissões (ADR 0040). Quem clipa pede (`createClip`); o app de quem transmite
 * corta os 2 min, pede o link de envio (`startClipUpload`), manda o MP4 para a pasta de rascunhos
 * do servidor pelo Rust e avisa que terminou (`finishClip`) ou que deu errado (`failClip`). Quem
 * clipou abre o rascunho no editor (`getClipDraft`), corta o trecho, pede o link do R2
 * (`startClipPublish`), envia e publica (`publishClip`), ou descarta (`discardClip`).
 */
import { apiJson, jsonRequest } from "../client";
import type {
	Clip,
	ClipDraftLink,
	ClipReady,
	ClipUpload,
	CreateClipRequest,
	FailClipRequest,
	PublishClipRequest,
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

/** `POST /api/clips/{id}/upload`: o link do rascunho para o `PUT` do MP4 (só quem transmite). */
export function startClipUpload(id: string): Promise<ClipUpload> {
	return apiJson<ClipUpload>(`${path(id)}/upload`, jsonRequest("POST", {}));
}

/** `POST /api/clips/{id}/ready`: o rascunho chegou; a API confere e avisa quem clipou. */
export function finishClip(id: string, ready: ClipReady): Promise<Clip> {
	return apiJson<Clip>(`${path(id)}/ready`, jsonRequest("POST", ready));
}

/** `POST /api/clips/{id}/fail`: o corte ou o envio deu errado. */
export function failClip(id: string, request: FailClipRequest): Promise<Clip> {
	return apiJson<Clip>(`${path(id)}/fail`, jsonRequest("POST", request));
}

/** `GET /api/clips/drafts`: os clipes seus que estão chegando ou esperam o editor. */
export function listClipDrafts(): Promise<Clip[]> {
	return apiJson<Clip[]>("/api/clips/drafts");
}

/** `GET /api/clips/{id}/draft`: o link do rascunho (vale 1 hora), só para quem clipou. */
export function getClipDraft(id: string): Promise<ClipDraftLink> {
	return apiJson<ClipDraftLink>(`${path(id)}/draft`);
}

/** `POST /api/clips/{id}/publish-upload`: o link do R2 para o trecho escolhido. */
export function startClipPublish(id: string): Promise<ClipUpload> {
	return apiJson<ClipUpload>(`${path(id)}/publish-upload`, jsonRequest("POST", {}));
}

/** `POST /api/clips/{id}/publish`: o trecho subiu; a API posta no #clipes em seu nome. */
export function publishClip(id: string, request: PublishClipRequest): Promise<Clip> {
	return apiJson<Clip>(`${path(id)}/publish`, jsonRequest("POST", request));
}

/** `POST /api/clips/{id}/discard`: o rascunho sai do servidor. */
export function discardClip(id: string): Promise<Clip> {
	return apiJson<Clip>(`${path(id)}/discard`, jsonRequest("POST", {}));
}
