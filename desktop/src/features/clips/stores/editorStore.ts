/**
 * O editor de clipes (emenda da ADR 0040): qual rascunho está aberto e quanto de cada rascunho já
 * chegou (o `clip.progress`, que a API manda enquanto quem transmite envia os 2 min).
 */
import { create } from "zustand";

export interface ClipProgress {
	received: number;
	total: number;
}

interface EditorState {
	/** O clipe aberto no editor, ou `null`. */
	openId: string | null;
	progress: Record<string, ClipProgress>;
}

export const useClipEditorStore = create<EditorState>()(() => ({
	openId: null,
	progress: {},
}));

export function openClipEditor(id: string): void {
	useClipEditorStore.setState({ openId: id });
}

export function closeClipEditor(): void {
	useClipEditorStore.setState({ openId: null });
}

export function setClipProgress(id: string, progress: ClipProgress): void {
	useClipEditorStore.setState((state) => ({
		progress: { ...state.progress, [id]: progress },
	}));
}

export function useClipProgress(id: string | null): ClipProgress | undefined {
	return useClipEditorStore((state) =>
		id === null ? undefined : state.progress[id],
	);
}
