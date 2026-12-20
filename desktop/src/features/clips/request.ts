/**
 * Pedir um clipe (ADR 0040): o botão Clipar e o atalho chamam `requestClip`. O pedido só registra
 * o clipe na API; quem corta é o app de quem transmite (`streamer.ts`), e o aviso de pronto chega
 * pelo tempo real (`realtime.ts`).
 */
import { toast } from "@/components/ui/toast";
import { createClip } from "@/lib/api";
import { clipLabel, requestErrorMessage } from "./model/clip";

/**
 * Pede o clipe dos últimos `seconds` da transmissão de `streamerId`. Devolve se a API aceitou; uma
 * recusa vira o aviso do canto. Com `whose` ("de Fulano", "da sua transmissão"), avisa também que o
 * pedido foi feito (o atalho, que não tem botão para mostrar). Com `deviceId`, é a tela de um
 * aparelho dessa pessoa (o Odin): quem corta é o Transmissor, não o app dela.
 */
export async function requestClip(
	streamerId: string,
	seconds: number,
	whose?: string,
	deviceId?: string,
): Promise<boolean> {
	try {
		await createClip({
			streamer_id: streamerId,
			seconds,
			...(deviceId ? { device_id: deviceId } : {}),
		});
		if (whose !== undefined) {
			toast.add({
				title: `Clipando ${clipLabel(seconds)} ${whose}`,
				description: "O clipe aparece no #clipes quando ficar pronto.",
				data: { compact: true },
			});
		}
		return true;
	} catch (error) {
		toast.add({
			title: "Não deu para clipar",
			description: requestErrorMessage(error),
			data: { tone: "error" },
		});
		return false;
	}
}
