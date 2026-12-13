/**
 * O overlay (ADR 0039). Espelha `commands/overlay.rs` e `overlay/mod.rs`: mudou lá, muda aqui.
 *
 * O resumo da voz e da transmissão (`overlay:state`) e os pedidos do overlay (`overlay:action`)
 * passam direto entre as duas janelas, pelo `emitTo`, sem o Rust: quem manda é a janela
 * principal (decisão 15). O Rust só decide quando o overlay aparece e leva as notificações.
 *
 * Fora do Tauri (o `pnpm dev` no navegador), nada aparece e ninguém escuta.
 */
import { isTauri } from "@tauri-apps/api/core";
import { emitTo, listen, type UnlistenFn } from "@tauri-apps/api/event";
import { call } from "./core";

/** O que as janelas sabem do overlay agora (`OverlayView`). */
export interface OverlayView {
	/** Há um jogo ou aplicativo com o overlay na frente. */
	active: boolean;
	/** Aberto pelo atalho. */
	open: boolean;
	name: string | null;
	exe: string | null;
	pid: number | null;
	game: boolean;
	/** A primeira vez deste jogo nesta sessão: a dica do atalho aparece. */
	first: boolean;
}

export const NO_OVERLAY: OverlayView = {
	active: false,
	open: false,
	name: null,
	exe: null,
	pid: null,
	game: false,
	first: false,
};

export type OverlayCorner =
	| "topLeft"
	| "topRight"
	| "bottomLeft"
	| "bottomRight";

/** Um cartão fixado, em fração do monitor. */
export interface OverlayCardPlace {
	pinned: boolean;
	x: number;
	y: number;
}

/** O que as Configurações › Overlay mudam (`OverlayPrefs`). */
export interface OverlayPrefs {
	enabled: boolean;
	fullscreenApps: boolean;
	corner: OverlayCorner;
	onlySpeaking: boolean;
	/** A opacidade do fundo dos cartões, de 0 a 100. */
	opacity: number;
	mutedWarning: boolean;
	notifications: boolean;
	/** Só menções e conversas privadas. */
	mentionsOnly: boolean;
	showText: boolean;
	cards: Record<string, OverlayCardPlace>;
}

export const DEFAULT_OVERLAY_PREFS: OverlayPrefs = {
	enabled: true,
	fullscreenApps: true,
	corner: "topLeft",
	onlySpeaking: false,
	opacity: 40,
	mutedWarning: true,
	notifications: true,
	mentionsOnly: true,
	showText: false,
	cards: {},
};

/** Um jogo ou aplicativo onde o overlay já abriu. */
export interface OverlayApp {
	exe: string;
	name: string;
	game: boolean;
	enabled: boolean;
	/** Da última vez, rodava em tela cheia exclusiva. */
	exclusive: boolean;
	lastSeen: number;
}

export interface OverlaySettingsView extends OverlayPrefs {
	apps: OverlayApp[];
}

export function overlayView(): Promise<OverlayView> {
	if (!isTauri()) return Promise.resolve(NO_OVERLAY);
	return call<OverlayView>("overlay_view");
}

/** O atalho: abre com um jogo na frente, ou fecha. */
export function overlayToggle(): Promise<void> {
	if (!isTauri()) return Promise.resolve();
	return call<void>("overlay_toggle");
}

/** Fecha o overlay aberto e devolve o foco ao jogo. */
export function overlayClose(): Promise<void> {
	if (!isTauri()) return Promise.resolve();
	return call<void>("overlay_close");
}

/** A página do overlay diz se tem algo a mostrar; sem nada, a janela esconde. */
export function overlayContent(content: boolean): Promise<void> {
	if (!isTauri()) return Promise.resolve();
	return call<void>("overlay_content", { content });
}

export function overlaySettings(): Promise<OverlaySettingsView> {
	if (!isTauri())
		return Promise.resolve({ ...DEFAULT_OVERLAY_PREFS, apps: [] });
	return call<OverlaySettingsView>("overlay_settings");
}

export function setOverlaySettings(prefs: OverlayPrefs): Promise<void> {
	if (!isTauri()) return Promise.resolve();
	return call<void>("overlay_set_settings", { prefs });
}

export function setOverlayAppEnabled(
	exe: string,
	enabled: boolean,
): Promise<void> {
	if (!isTauri()) return Promise.resolve();
	return call<void>("overlay_set_app_enabled", { exe, enabled });
}

export function forgetOverlayApp(exe: string): Promise<void> {
	if (!isTauri()) return Promise.resolve();
	return call<void>("overlay_forget_app", { exe });
}

function listenIfTauri<T>(
	event: string,
	callback: (payload: T) => void,
): Promise<UnlistenFn> {
	if (!isTauri()) return Promise.resolve(() => {});
	return listen<T>(event, (e) => callback(e.payload));
}

/** Em todas as janelas: o alvo do overlay mudou. */
export function onOverlayView(
	callback: (view: OverlayView) => void,
): Promise<UnlistenFn> {
	return listenIfTauri("overlay:visible", callback);
}

/** As configurações mudaram (por qualquer janela). */
export function onOverlaySettings(
	callback: (settings: OverlaySettingsView) => void,
): Promise<UnlistenFn> {
	return listenIfTauri("overlay:settings", callback);
}

/** No overlay: um cartão de notificação (o mesmo JSON da janela dos avisos). */
export function onOverlayNotification(
	callback: (card: unknown) => void,
): Promise<UnlistenFn> {
	return listenIfTauri("overlay:notification", callback);
}

/** Da janela principal para o overlay: o resumo da voz e da transmissão. */
export function publishOverlayState(state: unknown): Promise<void> {
	if (!isTauri()) return Promise.resolve();
	return emitTo("overlay", "overlay:state", state);
}

/** No overlay: o resumo que a janela principal publicou. */
export function onOverlayState(
	callback: (state: unknown) => void,
): Promise<UnlistenFn> {
	return listenIfTauri("overlay:state", callback);
}

/** Do overlay para a janela principal: um pedido (mutar, sair, transmitir...). */
export function sendOverlayAction(action: unknown): Promise<void> {
	if (!isTauri()) return Promise.resolve();
	return emitTo("main", "overlay:action", action);
}

/** Na janela principal: os pedidos do overlay. */
export function onOverlayAction(
	callback: (action: unknown) => void,
): Promise<UnlistenFn> {
	return listenIfTauri("overlay:action", callback);
}
