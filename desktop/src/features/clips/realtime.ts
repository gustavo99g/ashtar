/**
 * Os eventos dos clipes (ADR 0040 e a emenda do editor):
 *
 * - `clip.requested` chega só para quem transmite: o app corta os 2 min e manda o rascunho
 *   (`streamer.ts`) e avisa "Fulano clipou sua transmissão" quando foi outra pessoa;
 * - `clip.progress` chega só para quem clipou, enquanto o rascunho chega: a barra do editor;
 * - `clip.updated` chega para quem clipou e para quem transmite: quem clipou vê a lista de
 *   rascunhos em dia, o "Clipe pronto para editar" (se o editor não estiver aberto nele) ou o
 *   motivo da falha;
 * - `clips.full` chega só para o dono, no máximo uma vez por dia.
 */
import type { QueryClient } from "@tanstack/react-query";
import { toast } from "@/components/ui/toast";
import { chatKeys } from "@/features/chat";
import { identityKeys } from "@/features/identity";
import type { MeResponse, Person, ServerEvent } from "@/lib/api";
import { formatGigabytes } from "./model/clip";
import { rememberClip } from "./queries";
import {
	openClipEditor,
	setClipProgress,
	useClipEditorStore,
} from "./stores/editorStore";
import { produceClip } from "./streamer";

function myId(queryClient: QueryClient): string | null {
	return queryClient.getQueryData<MeResponse>(identityKeys.me())?.user.id ?? null;
}

/** O nome de `id` como o chat mostra, ou "Alguém" se a lista ainda não chegou. */
function nameOf(queryClient: QueryClient, id: string): string {
	const person = queryClient
		.getQueryData<Person[]>(chatKeys.people())
		?.find((p) => p.id === id);
	return person ? (person.display_name ?? person.nick) : "Alguém";
}

export function handleClipsRealtime(
	event: ServerEvent,
	queryClient: QueryClient,
): void {
	switch (event.type) {
		case "clip.requested": {
			const { clip } = event;
			const me = myId(queryClient);
			if (me !== null && clip.streamer_id !== me) return;
			// A tela de um aparelho (o Odin) quem corta e envia é o Transmissor.
			if (clip.device_id === null) void produceClip(clip);
			if (clip.clipper_id !== clip.streamer_id) {
				toast.add({
					title: `${nameOf(queryClient, clip.clipper_id)} clipou sua transmissão`,
					description: "Quem clipou escolhe o trecho antes de publicar no #clipes.",
					data: { compact: true },
				});
			}
			break;
		}
		case "clip.progress":
			setClipProgress(event.id, {
				received: event.received,
				total: event.total,
			});
			break;
		case "clip.updated": {
			const { clip } = event;
			if (clip.clipper_id !== myId(queryClient)) return;
			rememberClip(queryClient, clip);
			// O editor aberto nesse clipe já mostra tudo.
			if (useClipEditorStore.getState().openId === clip.id) break;
			if (clip.status === "draft") {
				toast.add({
					title: "Clipe pronto para editar",
					description: `Os últimos 2 min da transmissão de ${nameOf(queryClient, clip.streamer_id)}. Só você vê até publicar.`,
					data: { tone: "success" },
					actionProps: {
						children: "Editar",
						onClick: () => openClipEditor(clip.id),
					},
				});
			} else if (clip.status === "failed") {
				toast.add({
					title: "O clipe não saiu",
					description: clip.reason ?? "Tente de novo em instantes.",
					data: { tone: "error" },
				});
			}
			break;
		}
		case "clips.full":
			toast.add({
				title: "O espaço dos clipes está cheio",
				description: `${formatGigabytes(event.used_bytes)} de ${formatGigabytes(event.max_bytes)}. Apague clipes antigos no #clipes para abrir espaço.`,
				data: { tone: "warning" },
			});
			break;
	}
}
