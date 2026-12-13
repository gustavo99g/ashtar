import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
	DEFAULT_OVERLAY_PREFS,
	NO_OVERLAY,
	overlayClose,
	overlayContent,
	type OverlayView,
	sendOverlayAction,
} from "@/lib/tauri/commands";
import { OverlayRoot } from "../components/OverlayRoot";
import { EMPTY_STATE, type OverlayState } from "../model/state";

type Listener = (value: unknown) => void;
const listeners = vi.hoisted(() => new Map<string, (value: unknown) => void>());

vi.mock("@/lib/tauri/commands", async () => {
	const real = await vi.importActual<
		typeof import("@/lib/tauri/commands/overlay")
	>("@/lib/tauri/commands/overlay");
	const on = (name: string) =>
		vi.fn((callback: Listener) => {
			listeners.set(name, callback);
			return Promise.resolve(() => {});
		});
	return {
		NO_OVERLAY: real.NO_OVERLAY,
		DEFAULT_OVERLAY_PREFS: real.DEFAULT_OVERLAY_PREFS,
		overlayView: vi.fn(() => new Promise(() => {})),
		overlaySettings: vi.fn(() => new Promise(() => {})),
		overlayContent: vi.fn(() => Promise.resolve()),
		overlayClose: vi.fn(() => Promise.resolve()),
		setOverlaySettings: vi.fn(() => Promise.resolve()),
		sendOverlayAction: vi.fn(() => Promise.resolve()),
		notificationOpen: vi.fn(() => Promise.resolve()),
		onOverlayView: on("view"),
		onOverlaySettings: on("settings"),
		onOverlayState: on("state"),
		onOverlayNotification: on("notification"),
	};
});

const GAME: OverlayView = {
	...NO_OVERLAY,
	active: true,
	name: "Counter-Strike 2",
	exe: "C:\\cs2.exe",
	pid: 42,
	game: true,
};

const IN_ROOM: OverlayState = {
	...EMPTY_STATE,
	shortcut: "Alt+X",
	muteShortcut: "Ctrl+Shift+M",
	qualities: [
		{ id: "light", label: "Leve", spec: "720p · 60", description: "Leve." },
		{
			id: "motion",
			label: "Movimento",
			spec: "1080p · 60",
			description: "Para jogos e vídeos: prioriza a fluidez.",
		},
	],
	next: { quality: "motion", audio: "application", cursor: true },
	voice: {
		kind: "room",
		title: "Jogatina",
		channelId: "jogatina",
		connected: true,
		muted: false,
		deafened: false,
		serverMuted: false,
		mutedWarning: false,
		pushToTalk: null,
		members: [
			{
				id: "ana",
				nick: "ana",
				name: "Ana",
				speaking: true,
				micOff: false,
				deafened: false,
				sharing: false,
				isLocal: false,
			},
			{
				id: "eu",
				nick: "eu",
				name: "Eu",
				speaking: false,
				micOff: false,
				deafened: false,
				sharing: false,
				isLocal: true,
			},
		],
	},
};

function emit(name: string, value: unknown) {
	act(() => listeners.get(name)?.(value));
}

describe("o overlay", () => {
	beforeEach(() => {
		listeners.clear();
		vi.mocked(overlayContent).mockClear();
		vi.mocked(sendOverlayAction).mockClear();
		vi.mocked(overlayClose).mockClear();
	});

	it("sem jogo na frente não desenha nada e diz que não tem o que mostrar", () => {
		const { container } = render(<OverlayRoot />);
		emit("state", IN_ROOM);
		expect(container).toBeEmptyDOMElement();
		expect(overlayContent).toHaveBeenLastCalledWith(false);
	});

	it("no jogo, o cartão da sala com quem fala e a dica do atalho", () => {
		render(<OverlayRoot />);
		emit("view", { ...GAME, first: true });
		emit("state", IN_ROOM);
		expect(screen.getByText("Jogatina")).toBeInTheDocument();
		expect(screen.getByText("Ana")).toBeInTheDocument();
		expect(screen.getByText("Ashtar ativo · aperte")).toBeInTheDocument();
		expect(screen.getAllByText("Alt + X")[0]).toBeInTheDocument();
		expect(overlayContent).toHaveBeenLastCalledWith(true);
	});

	it("só quem fala: só as pílulas de quem fala", () => {
		render(<OverlayRoot />);
		emit("view", GAME);
		emit("settings", {
			...DEFAULT_OVERLAY_PREFS,
			onlySpeaking: true,
			apps: [],
		});
		emit("state", {
			...IN_ROOM,
			voice: {
				...IN_ROOM.voice,
				members: [
					{ ...IN_ROOM.voice!.members[0], speaking: false },
					IN_ROOM.voice!.members[1],
				],
			},
		});
		expect(screen.queryByText("Ana")).not.toBeInTheDocument();
		expect(screen.queryByText("Eu")).not.toBeInTheDocument();
		expect(screen.queryByRole("list", { name: "Falando agora" })).toBeNull();
	});

	it("no pressionar para falar, a sua tecla no cartão", () => {
		render(<OverlayRoot />);
		emit("view", GAME);
		emit("state", {
			...IN_ROOM,
			voice: { ...IN_ROOM.voice!, pushToTalk: "V" },
		});
		expect(screen.getByText("V")).toBeInTheDocument();
	});

	it("o selo da transmissão e o aviso de mudo embaixo do cartão", () => {
		render(<OverlayRoot />);
		emit("view", GAME);
		emit("state", {
			...IN_ROOM,
			voice: { ...IN_ROOM.voice!, mutedWarning: true },
			share: {
				...IN_ROOM.share,
				status: "active",
				startedAt: Date.now(),
				viewers: 3,
			},
		});
		expect(screen.getByText("TRANSMITINDO")).toBeInTheDocument();
		expect(screen.getByText("· 3 assistindo")).toBeInTheDocument();
		expect(screen.getByRole("alert")).toHaveTextContent("Você está mudo");
	});

	it("o atalho de mudo vira o aviso no alto", () => {
		render(<OverlayRoot />);
		emit("view", GAME);
		emit("state", IN_ROOM);
		emit("state", { ...IN_ROOM, voice: { ...IN_ROOM.voice!, muted: true } });
		expect(screen.getByRole("status")).toHaveTextContent("Microfone desligado");
		expect(screen.getByRole("status")).toHaveTextContent("Ctrl + Shift + M");
	});

	it("as notificações seguem o só menções e escondem o texto", () => {
		render(<OverlayRoot />);
		emit("view", GAME);
		const card = {
			key: "dm:d1",
			kind: "dm",
			person: { nick: "bia", displayName: "Bia" },
			title: "Bia",
			context: "Mensagem privada",
			body: "bora jogar?",
			sound: null,
			target: { kind: "dm", channelId: "d1" },
		};
		emit("notification", card);
		emit("notification", {
			...card,
			key: "stream:s:u",
			kind: "stream",
			title: "Caio",
			target: { kind: "stream", channelId: "s", userId: "u" },
		});
		expect(screen.getByText("Bia")).toBeInTheDocument();
		expect(screen.queryByText("Caio")).not.toBeInTheDocument();
		expect(screen.queryByText("bora jogar?")).not.toBeInTheDocument();
		expect(overlayContent).toHaveBeenLastCalledWith(true);
	});

	it("aberto: mutar, sair e transmitir o jogo viram pedidos", async () => {
		const user = userEvent.setup();
		render(<OverlayRoot />);
		emit("view", { ...GAME, open: true });
		emit("state", IN_ROOM);
		await user.click(
			screen.getByRole("button", { name: "Desativar microfone" }),
		);
		await user.click(screen.getByRole("button", { name: "Sair da sala" }));
		expect(
			screen.getByText("por cima de Counter-Strike 2"),
		).toBeInTheDocument();
		await user.click(screen.getByRole("radio", { name: "Sem áudio" }));
		await user.click(screen.getByRole("switch", { name: "Mostrar o cursor" }));
		await user.click(
			screen.getByRole("button", { name: /Transmitir Counter-Strike 2/ }),
		);
		expect(
			vi.mocked(sendOverlayAction).mock.calls.map(([action]) => action),
		).toEqual([
			{ kind: "mute", muted: true },
			{ kind: "leave" },
			{
				kind: "share",
				pid: 42,
				game: true,
				choice: { quality: "motion", audio: "off", cursor: false },
			},
		]);
		await user.click(screen.getByRole("button", { name: "Voltar ao jogo" }));
		expect(overlayClose).toHaveBeenCalled();
	});

	it("aberto e fora da voz: a lista de salas com Entrar", async () => {
		const user = userEvent.setup();
		render(<OverlayRoot />);
		emit("view", { ...GAME, open: true });
		emit("state", {
			...EMPTY_STATE,
			rooms: [
				{
					id: "jogatina",
					name: "Jogatina",
					people: [{ id: "a", nick: "ana", name: "Ana" }],
				},
				{ id: "papo", name: "Papo", people: [] },
			],
		});
		expect(screen.getByText("vazia")).toBeInTheDocument();
		await user.click(screen.getAllByRole("button", { name: "Entrar" })[0]);
		expect(sendOverlayAction).toHaveBeenCalledWith({
			kind: "join",
			channelId: "jogatina",
		});
	});

	it("transmitindo: o selo com quantos assistem e os controles", async () => {
		const user = userEvent.setup();
		render(<OverlayRoot />);
		emit("view", { ...GAME, open: true });
		emit("state", {
			...IN_ROOM,
			qualities: [
				{ id: "720p60", label: "Leve", spec: "720p · 60" },
				{ id: "1080p60", label: "Movimento", spec: "1080p · 60" },
			],
			share: {
				status: "active",
				title: "Counter-Strike 2",
				startedAt: Date.now(),
				viewers: 3,
				quality: "1080p60",
				audio: "application",
				paused: false,
				sharingTarget: true,
			},
		});
		expect(screen.getAllByText("3 assistindo").length).toBeGreaterThan(0);
		await user.click(screen.getByRole("radio", { name: "Leve" }));
		await user.click(screen.getByRole("button", { name: "Parar" }));
		expect(
			vi.mocked(sendOverlayAction).mock.calls.map(([action]) => action),
		).toEqual([{ kind: "quality", quality: "720p60" }, { kind: "stop" }]);
	});
});
