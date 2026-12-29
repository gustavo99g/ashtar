/**
 * Pedir um clipe (ADR 0040): o botão Clipar e o atalho chamam `requestClip`. O pedido só registra
 * o clipe na API; quem corta os 2 min é o app de quem transmite (`streamer.ts`), e o rascunho
 * chega a quem clipou pelo tempo real (`realtime.ts`), para o editor.
 */
import { toast } from "@/components/ui/toast";
import { type Clip, createClip } from "@/lib/api";
import { clipLabel, DRAFT_SECONDS, requestErrorMessage } from "./model/clip";

/**
 * Pede o clipe dos últimos 2 min da transmissão de `streamerId`. Devolve o clipe que a API
 * aceitou, ou `null`; uma recusa vira o aviso do canto. Com `whose` ("de Fulano", "da sua
 * transmissão"), avisa também que o pedido foi feito (o atalho, que não abre o editor). Com
 * `deviceId`, é a tela de um aparelho dessa pessoa (o Odin): quem corta é o Transmissor.
 */
export async function requestClip(
	streamerId: string,
	whose?: string,
	deviceId?: string,
): Promise<Clip | null> {
	try {
		const clip = await createClip({
			streamer_id: streamerId,
			seconds: DRAFT_SECONDS,
			...(deviceId ? { device_id: deviceId } : {}),
		});
		if (whose !== undefined) {
			toast.add({
				title: `Clipando ${clipLabel(DRAFT_SECONDS)} ${whose}`,
				description: "Ele chega em Rascunhos, no #clipes, para você escolher o trecho.",
				data: { compact: true },
			});
		}
		return clip;
	} catch (error) {
		toast.add({
			title: "Não deu para clipar",
			description: requestErrorMessage(error),
			data: { tone: "error" },
		});
		return null;
	}
}
