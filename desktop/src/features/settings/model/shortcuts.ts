/**
 * Os atalhos globais (ADR 0029, decisões 6 a 8): quais existem, os padrões e as combinações. A
 * combinação tem o formato que o Rust usa (`shortcuts/combo.rs`): a tecla pelo código virtual do
 * Windows (`VK_*`) ou um botão do mouse, e os modificadores.
 */

export type ShortcutId =
	| "mute"
	| "deafen"
	| "ptt"
	| "answer"
	| "decline"
	| "screenshot"
	| "clip"
	| "overlay"
	| "sound1"
	| "sound2"
	| "sound3"
	| "sound4";

export type MouseButton = "middle" | "x1" | "x2";

export interface Combo {
	ctrl: boolean;
	shift: boolean;
	alt: boolean;
	win: boolean;
	key: number | null;
	mouse: MouseButton | null;
}

/** Um atalho definido: a combinação e o nome dela, como o Windows deu ao gravar ("Ctrl+Shift+M"). */
export interface Shortcut {
	combo: Combo;
	label: string;
}

export type Shortcuts = Record<ShortcutId, Shortcut | null>;

export const SHORTCUT_IDS: readonly ShortcutId[] = [
	"mute",
	"deafen",
	"ptt",
	"answer",
	"decline",
	"screenshot",
	"clip",
	"overlay",
	"sound1",
	"sound2",
	"sound3",
	"sound4",
];

export const SHORTCUT_NAMES: Record<ShortcutId, string> = {
	mute: "Desativar microfone",
	deafen: "Desativar áudio",
	ptt: "Pressionar para falar",
	answer: "Atender ligação",
	decline: "Recusar ou desligar",
	screenshot: "Tirar print da transmissão",
	clip: "Clipar transmissão",
	overlay: "Abrir o overlay",
	sound1: "Tocar o som do lugar 1",
	sound2: "Tocar o som do lugar 2",
	sound3: "Tocar o som do lugar 3",
	sound4: "Tocar o som do lugar 4",
};

/** `Ctrl+Shift+` e a letra. */
function ctrlShift(letter: string): Shortcut {
	return {
		combo: {
			ctrl: true,
			shift: true,
			alt: false,
			win: false,
			key: letter.charCodeAt(0),
			mouse: null,
		},
		label: `Ctrl+Shift+${letter}`,
	};
}

/** `Ctrl+Alt+` e o número, os atalhos dos lugares do soundboard (v0.9). */
function ctrlAlt(digit: number): Shortcut {
	return {
		combo: {
			ctrl: true,
			shift: false,
			alt: true,
			win: false,
			key: 0x30 + digit,
			mouse: null,
		},
		label: `Ctrl+Alt+${digit}`,
	};
}

/**
 * `Alt+X`, o atalho do overlay (ADR 0039, decisão 14). O canvas usava `Alt+\``, mas no ABNT2 a
 * crase é tecla morta; e `Alt+Z` já é o overlay da AMD e da NVIDIA (Kid, 13/12).
 */
const OVERLAY_SHORTCUT: Shortcut = {
	combo: {
		ctrl: false,
		shift: false,
		alt: true,
		win: false,
		key: "X".charCodeAt(0),
		mouse: null,
	},
	label: "Alt+X",
};

export const DEFAULT_SHORTCUTS: Shortcuts = {
	mute: ctrlShift("M"),
	deafen: ctrlShift("D"),
	ptt: null,
	answer: ctrlShift("A"),
	decline: ctrlShift("E"),
	screenshot: ctrlShift("P"),
	clip: ctrlShift("K"),
	overlay: OVERLAY_SHORTCUT,
	sound1: ctrlAlt(1),
	sound2: ctrlAlt(2),
	sound3: ctrlAlt(3),
	sound4: ctrlAlt(4),
};

export function sameCombo(a: Combo, b: Combo): boolean {
	return (
		a.ctrl === b.ctrl &&
		a.shift === b.shift &&
		a.alt === b.alt &&
		a.win === b.win &&
		a.key === b.key &&
		a.mouse === b.mouse
	);
}

/** A tecla Esc sozinha: na gravação, desiste. */
export function isEscape(combo: Combo): boolean {
	return (
		combo.key === 0x1b &&
		!combo.ctrl &&
		!combo.shift &&
		!combo.alt &&
		!combo.win
	);
}

/** Quem já usa `combo`, fora `except`. */
export function usedBy(
	shortcuts: Shortcuts,
	combo: Combo,
	except: ShortcutId,
): ShortcutId | null {
	for (const id of SHORTCUT_IDS) {
		const shortcut = shortcuts[id];
		if (id !== except && shortcut && sameCombo(shortcut.combo, combo)) {
			return id;
		}
	}
	return null;
}

/** As teclas do nome, uma por caixinha: "Ctrl+Shift+M" vira Ctrl, Shift e M. Um "+" sozinho fica. */
export function labelKeys(label: string): string[] {
	return label.split(/\+(?=.)/).filter((part) => part !== "");
}

const MOUSE: readonly MouseButton[] = ["middle", "x1", "x2"];

function readCombo(value: unknown): Combo | null {
	if (typeof value !== "object" || value === null) return null;
	const v = value as Record<string, unknown>;
	const flag = (key: string) => v[key] === true;
	const key =
		typeof v.key === "number" &&
		Number.isInteger(v.key) &&
		v.key > 0 &&
		v.key < 256
			? v.key
			: null;
	const mouse = MOUSE.includes(v.mouse as MouseButton)
		? (v.mouse as MouseButton)
		: null;
	if ((key === null) === (mouse === null)) return null;
	return {
		ctrl: flag("ctrl"),
		shift: flag("shift"),
		alt: flag("alt"),
		win: flag("win"),
		key,
		mouse,
	};
}

/** Lê do disco: um atalho estranho vira "sem atalho"; um que nunca foi mexido, o padrão. */
export function readShortcuts(saved: unknown): Shortcuts {
	const value = (
		typeof saved === "object" && saved !== null ? saved : {}
	) as Record<string, unknown>;
	const shortcuts = { ...DEFAULT_SHORTCUTS };
	for (const id of SHORTCUT_IDS) {
		if (!(id in value)) continue;
		const entry = value[id] as { combo?: unknown; label?: unknown } | null;
		const combo = entry ? readCombo(entry.combo) : null;
		shortcuts[id] =
			combo && typeof entry?.label === "string" && entry.label !== ""
				? { combo, label: entry.label }
				: null;
	}
	return shortcuts;
}
