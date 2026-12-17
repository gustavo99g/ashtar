/**
 * O que não depende de React nos clipes (ADR 0040): os nomes das durações e as frases dos erros.
 */
import { isApiError } from "@/lib/api";

/** "30 s", "1 min" ou "2 min". */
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
