/**
 * Se o aviso "Você está mutado" está na tela agora (`useMutedWarning`). O painel de voz desenha o
 * aviso; o overlay (ADR 0039) lê daqui, sem abrir um segundo detector no microfone.
 */
import { create } from "zustand";

export const useMutedWarningVisible = create<{ visible: boolean }>()(() => ({
	visible: false,
}));
