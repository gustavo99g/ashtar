/**
 * Os rascunhos de quem clipou: a lista do `GET /api/clips/drafts`, que o tempo real mantém em dia
 * (`clip.updated`), e o link de cada um para o editor.
 */
import { type QueryClient, useQuery } from "@tanstack/react-query";
import { useOptionalMe, useSession } from "@/features/identity";
import { type Clip, getClip, getClipDraft, listClipDrafts } from "@/lib/api";
import { isOpen } from "./model/clip";

export const clipKeys = {
	drafts: () => ["clips", "drafts"] as const,
	one: (id: string) => ["clips", "one", id] as const,
	draftLink: (id: string) => ["clips", "draft-link", id] as const,
};

/** Os clipes seus que estão chegando ou esperam o editor, do mais novo ao mais velho. */
export function useClipDrafts() {
	const connected = useSession().status === "connected";
	const allowed = useOptionalMe()?.can_create_clips === true;
	return useQuery({
		queryKey: clipKeys.drafts(),
		queryFn: listClipDrafts,
		enabled: connected && allowed,
		staleTime: 60_000,
	});
}

/** Um clipe: o da lista de rascunhos, se estiver lá, ou o do `GET /api/clips/{id}`. */
export function useClip(id: string | null) {
	const drafts = useClipDrafts().data;
	const listed = id ? drafts?.find((clip) => clip.id === id) : undefined;
	const fetched = useQuery({
		queryKey: clipKeys.one(id ?? ""),
		queryFn: () => getClip(id ?? ""),
		enabled: id !== null && listed === undefined,
	});
	return listed ?? fetched.data;
}

/** O link do rascunho (vale 1 hora; renova antes). Só quando o rascunho chegou. */
export function useDraftLink(id: string, ready: boolean) {
	return useQuery({
		queryKey: clipKeys.draftLink(id),
		queryFn: () => getClipDraft(id),
		enabled: ready,
		staleTime: 40 * 60_000,
		refetchInterval: 40 * 60_000,
		// Trocar o link no meio faz o vídeo recomeçar.
		refetchOnWindowFocus: false,
	});
}

/** Põe o clipe novo ou mudado na lista de rascunhos (e tira os que fecharam). */
export function rememberClip(queryClient: QueryClient, clip: Clip): void {
	queryClient.setQueryData(clipKeys.one(clip.id), clip);
	queryClient.setQueryData<Clip[]>(clipKeys.drafts(), (list) => {
		if (!list) return list;
		if (!isOpen(clip)) return list.filter((item) => item.id !== clip.id);
		const known = list.some((item) => item.id === clip.id);
		return known
			? list.map((item) => (item.id === clip.id ? clip : item))
			: [clip, ...list];
	});
}
