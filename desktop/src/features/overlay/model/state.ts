/**
 * O que passa entre a janela principal e o overlay (ADR 0039, decisão 15). A principal publica o
 * resumo ([`OverlayState`]) sempre que algo muda; o overlay devolve só pedidos
 * ([`OverlayAction`]). O JSON passa de uma janela para a outra sem tipo: cada lado confere o que
 * recebeu ([`parseOverlayState`], [`parseOverlayAction`]).
 */

/** Uma pessoa no cartão da sala. */
export interface OverlayMember {
	id: string;
	nick: string;
	name: string;
	speaking: boolean;
	micOff: boolean;
	deafened: boolean;
	sharing: boolean;
	isLocal: boolean;
}

/** Uma sala do grupo, para o "entrar numa sala" (quadro "Overlay — entrar numa sala"). */
export interface OverlayRoom {
	id: string;
	name: string;
	people: { id: string; nick: string; name: string }[];
}

export interface OverlayVoice {
	kind: "room" | "call";
	/** O nome da sala, ou com quem é a ligação. */
	title: string;
	/** `null` numa ligação. */
	channelId: string | null;
	connected: boolean;
	muted: boolean;
	deafened: boolean;
	/** Silenciada pela moderação: o mudo não sai pelo overlay. */
	serverMuted: boolean;
	members: OverlayMember[];
	/** "Você está mudo": falou com o microfone mutado (o mesmo aviso do painel de voz). */
	mutedWarning: boolean;
	/**
	 * No Pressionar para falar, a tecla ("V"), ou `""` sem atalho; `null` na detecção de voz
	 * (quadro "Overlay — pressionar para falar").
	 */
	pushToTalk: string | null;
}

export type OverlayAudio = "off" | "application" | "system";

/** A qualidade, o áudio e o cursor que o Transmitir do overlay usa (o mesmo do cartão do jogo). */
export interface OverlayShareChoice {
	quality: string;
	audio: OverlayAudio;
	cursor: boolean;
}

export interface OverlayQuality {
	id: string;
	label: string;
	spec: string;
	/** "Para jogos e vídeos: prioriza a fluidez." */
	description: string;
}

export interface OverlayShare {
	status: "idle" | "starting" | "active";
	/** O que está no ar: o título da janela ou da tela. */
	title: string | null;
	startedAt: number | null;
	viewers: number;
	quality: string | null;
	/** O áudio da transmissão: desligado, do aplicativo ou de todo o sistema. */
	audio: OverlayAudio;
	paused: boolean;
	/** Transmitindo justamente o jogo ou o aplicativo do overlay. */
	sharingTarget: boolean;
}

export interface OverlayState {
	voice: OverlayVoice | null;
	share: OverlayShare;
	rooms: OverlayRoom[];
	qualities: OverlayQuality[];
	/** O nome do atalho de abrir ("Alt+`"), ou `null` sem atalho. */
	shortcut: string | null;
	/** O atalho de mudo, para o aviso no alto (quadro "Overlay — atalho de mudo"). */
	muteShortcut: string | null;
	/** O que o Transmitir já vem marcado. */
	next: OverlayShareChoice;
}

export const EMPTY_STATE: OverlayState = {
	voice: null,
	share: {
		status: "idle",
		title: null,
		startedAt: null,
		viewers: 0,
		quality: null,
		audio: "off",
		paused: false,
		sharingTarget: false,
	},
	rooms: [],
	qualities: [],
	shortcut: null,
	muteShortcut: null,
	next: { quality: "", audio: "application", cursor: true },
};

export type OverlayAction =
	| { kind: "mute"; muted: boolean }
	| { kind: "deafen"; deafened: boolean }
	| { kind: "leave" }
	| { kind: "join"; channelId: string }
	/** Transmitir o jogo ou o aplicativo do overlay (o processo `pid`), com a escolha do cartão. */
	| { kind: "share"; pid: number; game: boolean; choice?: OverlayShareChoice }
	| { kind: "quality"; quality: string }
	| { kind: "audio"; audio: OverlayAudio }
	| { kind: "pause"; paused: boolean }
	| { kind: "stop" };

function isRecord(value: unknown): value is Record<string, unknown> {
	return typeof value === "object" && value !== null;
}

/** Confere o resumo que chegou; o que não tem a forma certa vira `null` (o overlay ignora). */
export function parseOverlayState(value: unknown): OverlayState | null {
	if (!isRecord(value) || !isRecord(value.share)) return null;
	if (!Array.isArray(value.rooms) || !Array.isArray(value.qualities))
		return null;
	if (value.voice !== null && !isRecord(value.voice)) return null;
	if (isRecord(value.voice) && !Array.isArray(value.voice.members)) return null;
	return value as unknown as OverlayState;
}

const AUDIO = ["off", "application", "system"];

function parseChoice(value: unknown): OverlayShareChoice | null {
	if (!isRecord(value)) return null;
	if (typeof value.quality !== "string" || value.quality === "") return null;
	if (!AUDIO.includes(value.audio as string)) return null;
	if (typeof value.cursor !== "boolean") return null;
	return {
		quality: value.quality,
		audio: value.audio as OverlayAudio,
		cursor: value.cursor,
	};
}

export function parseOverlayAction(value: unknown): OverlayAction | null {
	if (!isRecord(value) || typeof value.kind !== "string") return null;
	switch (value.kind) {
		case "mute":
			return typeof value.muted === "boolean"
				? { kind: "mute", muted: value.muted }
				: null;
		case "deafen":
			return typeof value.deafened === "boolean"
				? { kind: "deafen", deafened: value.deafened }
				: null;
		case "leave":
		case "stop":
			return { kind: value.kind };
		case "join":
			return typeof value.channelId === "string" && value.channelId !== ""
				? { kind: "join", channelId: value.channelId }
				: null;
		case "share": {
			if (
				typeof value.pid !== "number" ||
				!Number.isInteger(value.pid) ||
				value.pid <= 0
			)
				return null;
			const choice = parseChoice(value.choice);
			return {
				kind: "share",
				pid: value.pid,
				game: value.game === true,
				...(choice ? { choice } : {}),
			};
		}
		case "quality":
			return typeof value.quality === "string"
				? { kind: "quality", quality: value.quality }
				: null;
		case "audio":
			return AUDIO.includes(value.audio as string)
				? {
						kind: "audio",
						audio: value.audio as OverlayAudio,
					}
				: null;
		case "pause":
			return typeof value.paused === "boolean"
				? { kind: "pause", paused: value.paused }
				: null;
		default:
			return null;
	}
}

/**
 * Quem aparece no cartão passivo: todos, ou só quem fala (quadro "Overlay — só quem fala": com
 * todo mundo quieto, nada aparece; o aviso de mudo é à parte). A ordem é a da sala, para o cartão
 * não pular a cada fala.
 */
export function visibleMembers(
	members: readonly OverlayMember[],
	onlySpeaking: boolean,
): OverlayMember[] {
	if (!onlySpeaking) return [...members];
	return members.filter((member) => member.speaking);
}

/** Quanto tempo no ar, como o selo mostra: "4:07" ou "1:02:33". */
export function airTime(startedAt: number, now: number): string {
	const total = Math.max(0, Math.floor((now - startedAt) / 1000));
	const hours = Math.floor(total / 3600);
	const minutes = Math.floor((total % 3600) / 60);
	const seconds = String(total % 60).padStart(2, "0");
	return hours > 0
		? `${hours}:${String(minutes).padStart(2, "0")}:${seconds}`
		: `${minutes}:${seconds}`;
}

/** A forma mínima de um cartão de notificação que o overlay precisa para filtrar. */
interface CardKind {
	kind: string;
}

/**
 * Se o cartão de notificação aparece no overlay: com as notificações ligadas, e no "só menções"
 * só as conversas privadas e as menções (o "começou a transmitir" fica de fora). A ligação não
 * passa por aqui: ela segue na janela dos avisos.
 */
export function showsCard(
	card: CardKind,
	prefs: { notifications: boolean; mentionsOnly: boolean },
): boolean {
	if (!prefs.notifications) return false;
	if (prefs.mentionsOnly) return card.kind === "dm" || card.kind === "channel";
	return true;
}
