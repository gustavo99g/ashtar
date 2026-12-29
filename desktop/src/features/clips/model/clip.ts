/**
 * O que não depende de React nos clipes (ADR 0040): os nomes das durações, as frases dos erros e as
 * contas do editor.
 */
import { type Clip, isApiError } from "@/lib/api";

/** O Clipar pega sempre os últimos 2 min; o trecho se escolhe no editor. */
export const DRAFT_SECONDS = 120;
/** O menor trecho que dá para publicar. */
export const MIN_CLIP_MS = 1000;
/** O trecho que o editor sugere ao abrir: os últimos 30 s (o lance costuma ser no fim). */
export const SUGGESTED_MS = 30_000;
/** O título vai até 100 letras. */
export const TITLE_MAX = 100;

/** Ainda não publicado nem descartado: chegando ou esperando o editor. */
export function isOpen(clip: Clip): boolean {
	return (
		clip.status === "requested" ||
		clip.status === "uploading" ||
		clip.status === "draft" ||
		clip.status === "publishing"
	);
}

/** Quem transmite ainda está mandando os 2 min. */
export function isArriving(clip: Clip): boolean {
	return clip.status === "requested" || clip.status === "uploading";
}

/** "1:02" (minutos e segundos). */
export function clock(ms: number): string {
	const total = Math.max(0, Math.floor(ms / 1000));
	return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}

/** A duração do trecho: "35 s", "8,5 s" abaixo de 10 s, ou "1:05". */
export function lengthLabel(ms: number): string {
	if (ms >= 60_000) return clock(ms);
	if (ms < 10_000) return `${(Math.round(ms / 100) / 10).toString().replace(".", ",")} s`;
	return `${Math.round(ms / 1000)} s`;
}

/** "some em 23 h" ou "some em 40 min", do `draft_until` (Unix, em segundos). */
export function expiresLabel(until: number | null, nowMs: number): string | null {
	if (until === null) return null;
	const minutes = Math.max(0, Math.floor((until * 1000 - nowMs) / 60_000));
	return minutes >= 60
		? `some em ${Math.floor(minutes / 60)} h`
		: `some em ${Math.max(1, minutes)} min`;
}

/** "clipado agora", "clipado há 4 min", "clipado há 2 h". */
export function clippedLabel(requestedAt: number, nowMs: number): string {
	const minutes = Math.floor((nowMs - requestedAt * 1000) / 60_000);
	if (minutes < 1) return "clipado agora";
	if (minutes < 60) return `clipado há ${minutes} min`;
	return `clipado há ${Math.floor(minutes / 60)} h`;
}

/** "52 de 81 MB". */
export function megabytesLabel(received: number, total: number): string {
	const mb = (bytes: number) => Math.round(bytes / 1024 ** 2);
	return `${mb(received)} de ${mb(total)} MB`;
}

export interface Selection {
	start: number;
	end: number;
}

/** O trecho sugerido de um rascunho de `durationMs`. */
export function suggestedSelection(durationMs: number): Selection {
	return { start: Math.max(0, durationMs - SUGGESTED_MS), end: durationMs };
}

/**
 * Move uma alça para `at` (ms) sem passar da outra: o trecho fica dentro do rascunho e com pelo
 * menos [`MIN_CLIP_MS`].
 */
export function moveEdge(
	selection: Selection,
	edge: "start" | "end",
	at: number,
	durationMs: number,
): Selection {
	const min = Math.min(MIN_CLIP_MS, durationMs);
	if (edge === "start") {
		const start = Math.min(Math.max(0, at), selection.end - min);
		return { start: Math.max(0, start), end: selection.end };
	}
	const end = Math.max(Math.min(durationMs, at), selection.start + min);
	return { start: selection.start, end: Math.min(durationMs, end) };
}

/** "30 s", "1 min" ou "2 min" (os avisos do pedido). */
export function clipLabel(seconds: number): string {
	return seconds < 60 ? `${seconds} s` : `${seconds / 60} min`;
}

/** A frase para quem clipou, a partir do erro do `POST /api/clips`. */
export function requestErrorMessage(error: unknown): string {
	if (isApiError(error)) {
		switch (error.kind) {
			case "too_many_clips":
				return "Muitos clipes na última hora. Espere um pouco.";
			case "clips_full":
				return "O espaço dos clipes está cheio. Avise o dono do servidor.";
			case "clips_off":
				return "Os clipes não estão ligados neste servidor.";
			case "file_too_large":
				return "O clipe ficou grande demais (o limite é 250 MB). Escolha um trecho menor.";
			case "forbidden":
				return "Você não pode clipar esta transmissão.";
		}
		return error.message;
	}
	return "Tente de novo em instantes.";
}

/** O motivo que vai para o `POST /api/clips/{id}/fail`, de um erro do corte ou do envio. */
export function failureReason(error: unknown): string {
	if (typeof error === "object" && error !== null && "message" in error) {
		const message = String(error.message).trim();
		if (message) return message.slice(0, 200);
	}
	return "Não deu para fazer o clipe.";
}

/** Base64 para um `Blob`. */
export function base64Blob(base64: string, type: string): Blob {
	const binary = atob(base64);
	const bytes = new Uint8Array(binary.length);
	for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
	return new Blob([bytes], { type });
}

/** "1,2 GB" (com vírgula, como o resto do app). */
export function formatGigabytes(bytes: number): string {
	return `${(bytes / 1024 ** 3).toFixed(1).replace(".", ",")} GB`;
}
