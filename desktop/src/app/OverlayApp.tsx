/**
 * Raiz do overlay (`overlay.html`, criada pelo `overlay/mod.rs`, ADR 0039): os cartões por cima do
 * jogo, com o tema do app. Não tem router, sessão nem tempo real; quem manda é a janela principal.
 *
 * Aberto, o overlay tem o foco, e o gancho do Windows não vê as teclas (como na janela principal):
 * o Esc fecha, e as outras teclas vão para o Rust como as da janela principal, para o atalho do
 * overlay fechar e os de mudo e surdo continuarem valendo.
 */
import "@/styles/App.css";
import { useEffect } from "react";
import { OverlayRoot } from "@/features/overlay/window";
import { useApplyTheme } from "@/features/settings";
import { overlayClose, shortcutInput } from "@/lib/tauri/commands";
import { keyInput, mouseInput } from "./windowInput";

export function OverlayApp() {
	useApplyTheme();

	useEffect(() => {
		const onKey = (event: KeyboardEvent) => {
			if (event.type === "keydown" && event.key === "Escape") {
				void overlayClose().catch(() => {});
				return;
			}
			if (event.repeat) return;
			const input = keyInput(event);
			if (input)
				shortcutInput(input, event.type === "keydown").catch(() => {});
		};
		const onMouse = (event: MouseEvent) => {
			const input = mouseInput(event.button);
			if (input)
				shortcutInput(input, event.type === "mousedown").catch(() => {});
		};
		const options = { capture: true };
		window.addEventListener("keydown", onKey, options);
		window.addEventListener("keyup", onKey, options);
		window.addEventListener("mousedown", onMouse, options);
		window.addEventListener("mouseup", onMouse, options);
		return () => {
			window.removeEventListener("keydown", onKey, options);
			window.removeEventListener("keyup", onKey, options);
			window.removeEventListener("mousedown", onMouse, options);
			window.removeEventListener("mouseup", onMouse, options);
		};
	}, []);

	return <OverlayRoot />;
}
