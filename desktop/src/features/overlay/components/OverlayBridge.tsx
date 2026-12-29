/**
 * O lado da janela principal do overlay (ADR 0039, decisão 15). Não desenha nada.
 *
 * - Com o overlay ativo (um jogo ou aplicativo em tela cheia na frente), publica o resumo da voz,
 *   da transmissão e das salas (`overlay:state`) a cada mudança. Inativo, não publica: o overlay
 *   recebe o resumo inteiro quando volta a ficar ativo.
 * - Recebe os pedidos do overlay (`overlay:action`) e faz como os botões do painel fariam.
 *
 * Quem está na sala e quem fala vem do LiveKit, que só existe dentro da sala conectada: o
 * [`LiveMembersFeed`] mora dentro dela e escreve num store.
 */
import { isLinux } from "@/lib/platform";
import { useQueries } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState } from "react";
import { create } from "zustand";
import { toast } from "@/components/ui/toast";
import { useActivityStore } from "@/features/activity";
import { allChannels, useOptionalChannelLayout } from "@/features/channels";
import { useSession } from "@/features/identity";
import {
	quickShareChoice,
	type ScreenShareController,
	type ShareChoice,
	shareProcessWindow,
	useScreenShareState,
	useShareViewerList,
} from "@/features/screen-share";
import { useShortcuts } from "@/features/settings";
import {
	shareGame,
	useConnectedRoomName,
	useLiveMembers,
	useInputChoice,
	useMutedWarningVisible,
	useVoice,
	voiceKeys,
} from "@/features/voice";
import { listVoiceParticipants } from "@/lib/api";
import {
	type AudioMode,
	NO_OVERLAY,
	overlayClose,
	onOverlayAction,
	onOverlayView,
	type OverlayView,
	overlayView,
	publishOverlayState,
	type Quality,
} from "@/lib/tauri/commands";
import {
	type OverlayAction,
	type OverlayMember,
	type OverlayRoom,
	type OverlayShare,
	type OverlayState,
	parseOverlayAction,
} from "../model/state";
import { OVERLAY_QUALITIES } from "../model/qualities";

/** Quem está na sala agora, pelo LiveKit. Vazio fora da sala. */
const useOverlayMembers = create<{ members: OverlayMember[] }>()(() => ({
	members: [],
}));

function sameMembers(a: OverlayMember[], b: OverlayMember[]): boolean {
	return JSON.stringify(a) === JSON.stringify(b);
}

/** Dentro da sala conectada: copia quem está e quem fala para o store. */
function LiveMembersFeed() {
	const live = useLiveMembers();
	const members: OverlayMember[] = live.map((member) => ({
		id: member.id,
		nick: member.nick,
		name: member.name,
		speaking: member.speaking === true,
		micOff: member.micOff === true,
		deafened: member.deafened === true,
		sharing: member.sharing,
		isLocal: member.isLocal,
	}));
	useEffect(() => {
		if (!sameMembers(useOverlayMembers.getState().members, members)) {
			useOverlayMembers.setState({ members });
		}
	});
	useEffect(() => () => useOverlayMembers.setState({ members: [] }), []);
	return null;
}

/** O alvo do overlay agora, pelo Rust. */
function useOverlayView(): OverlayView {
	const [view, setView] = useState<OverlayView>(NO_OVERLAY);
	useEffect(() => {
		let alive = true;
		void overlayView()
			.then((current) => {
				if (alive) setView(current);
			})
			.catch(() => {});
		const stop = onOverlayView(setView);
		return () => {
			alive = false;
			void stop.then((unlisten) => unlisten());
		};
	}, []);
	return view;
}

/** As salas do grupo com quem está em cada uma (as mesmas consultas da coluna de canais). */
function useOverlayRooms(enabled: boolean): OverlayRoom[] {
	const layout = useOptionalChannelLayout();
	const connected = useSession().status === "connected";
	const rooms = layout
		? allChannels(layout).filter((channel) => channel.kind === "voice")
		: [];
	const lists = useQueries({
		queries: rooms.map((room) => ({
			queryKey: voiceKeys.participants(room.id),
			queryFn: () => listVoiceParticipants(room.id),
			enabled: connected && enabled,
			staleTime: 0,
		})),
	});
	return rooms.map((room, index) => ({
		id: room.id,
		name: room.name,
		people: (lists[index]?.data ?? []).map((person) => ({
			id: person.user_id,
			nick: person.nick,
			name: person.display_name ?? person.nick,
		})),
	}));
}

function shareSummary(
	controller: ScreenShareController | null,
	state: ReturnType<typeof useScreenShareState>,
	viewers: number,
	target: OverlayView,
): OverlayShare {
	if (state.status === "active") {
		return {
			status: "active",
			title: state.source.title,
			startedAt: state.startedAt,
			viewers,
			quality: state.quality,
			audio: state.audioMode.mode,
			paused: state.paused,
			sharingTarget:
				target.pid !== null && state.source.processId === target.pid,
		};
	}
	return {
		status: controller && state.status === "starting" ? "starting" : "idle",
		title: null,
		startedAt: null,
		viewers: 0,
		quality: null,
		audio: "off",
		paused: false,
		sharingTarget: false,
	};
}

function failed(title: string, error: unknown): void {
	toast.add({
		title,
		description:
			typeof error === "object" && error !== null && "message" in error
				? String(error.message)
				: "Tente de novo pelo painel de voz.",
		data: { tone: "error" },
	});
}

export function OverlayBridge() {
	const view = useOverlayView();
	const voice = useVoice();
	const roomName = useConnectedRoomName();
	const members = useOverlayMembers((state) => state.members);
	const mutedWarning = useMutedWarningVisible((state) => state.visible);
	const share = useScreenShareState(voice.screenShare);
	const viewers = useShareViewerList((state) => state.viewers.length);
	const shortcut = useShortcuts((state) => state.overlay?.label ?? null);
	const muteShortcut = useShortcuts((state) => state.mute?.label ?? null);
	const pttKey = useShortcuts((state) => state.ptt?.label ?? "");
	const pushToTalk = useInputChoice((state) => state.mode === "ptt");
	const inVoice = voice.voiceKind !== null;
	const rooms = useOverlayRooms(view.active && !inVoice);

	const state: OverlayState = useMemo(
		() => ({
			voice:
				voice.voiceKind === null
					? null
					: {
							kind: voice.voiceKind === "room" ? "room" : "call",
							title:
								voice.voiceKind === "room"
									? roomName
									: (voice.voiceTitle ?? "Ligação"),
							channelId:
								voice.voiceKind === "room" ? voice.voiceChannelId : null,
							connected: voice.connectionState === "connected",
							muted: voice.isMuted,
							deafened: voice.isDeafened,
							serverMuted: voice.serverMuted,
							members,
							mutedWarning,
							pushToTalk: pushToTalk ? pttKey : null,
						},
			share: shareSummary(voice.screenShare, share, viewers, view),
			rooms,
			qualities: OVERLAY_QUALITIES,
			shortcut,
			muteShortcut,
			// Lido na hora: muda só quando alguém transmite pelo seletor ou nas configurações.
			next: quickShareChoice(),
		}),
		[
			voice,
			roomName,
			members,
			mutedWarning,
			pushToTalk,
			pttKey,
			share,
			viewers,
			view,
			rooms,
			shortcut,
			muteShortcut,
		],
	);

	const serialized = JSON.stringify(state);
	useEffect(() => {
		if (!view.active) return;
		void publishOverlayState(JSON.parse(serialized)).catch(() => {});
	}, [view.active, serialized]);

	const latest = useRef({ voice });
	latest.current = { voice };
	useEffect(() => {
		const stop = onOverlayAction((value) => {
			const action = parseOverlayAction(value);
			if (action) void act(action, latest.current.voice);
		});
		return () => void stop.then((unlisten) => unlisten());
	}, []);

	return voice.room ? <LiveMembersFeed /> : null;
}

type Voice = ReturnType<typeof useVoice>;

/** Faz o pedido do overlay como o botão do painel faria. */
export async function act(action: OverlayAction, voice: Voice): Promise<void> {
	const controller = voice.screenShare;
	switch (action.kind) {
		case "mute":
			await (action.muted ? voice.mute() : voice.unmute());
			return;
		case "deafen":
			await (action.deafened ? voice.deafen() : voice.undeafen());
			return;
		case "leave":
			voice.leave();
			return;
		case "join":
			voice.join(action.channelId);
			return;
		case "share": {
			if (!controller) return;
			const picked = action.choice;
			const choice =
				picked && OVERLAY_QUALITIES.some((q) => q.id === picked.quality)
					? (picked as ShareChoice)
					: undefined;
			// O diálogo do sistema abre por baixo do overlay: ele sai da frente antes.
			if (isLinux()) await overlayClose();
			const game = useActivityStore.getState().game;
			if (
				action.game &&
				game &&
				(game.pid === action.pid || game.family.includes(action.pid))
			) {
				await shareGame(controller, game, choice);
				return;
			}
			try {
				const found = await shareProcessWindow(
					controller,
					action.pid,
					choice,
				);
				if (!found && !isLinux())
					failed(
						"Não deu para transmitir",
						new Error("A janela não está na lista de janelas."),
					);
			} catch (error) {
				failed("Não deu para transmitir", error);
			}
			return;
		}
		case "quality":
			if (!controller || !OVERLAY_QUALITIES.some((q) => q.id === action.quality))
				return;
			await controller
				.update({ kind: "quality", quality: action.quality as Quality })
				.catch((error: unknown) => failed("Não deu para trocar a qualidade", error));
			return;
		case "audio": {
			if (!controller) return;
			const state = controller.getState();
			if (state.status !== "active") return;
			let audio: AudioMode;
			if (action.audio === "application") {
				// No Linux a fonte não diz de que programa é: vale o jogo aberto.
				const processId =
					state.source.processId ??
					(isLinux() ? useActivityStore.getState().game?.pid : null) ??
					null;
				if (processId === null) return;
				audio = { mode: "application", processId };
			} else {
				audio = { mode: action.audio };
			}
			await controller
				.update({ kind: "audio", audio })
				.catch((error: unknown) => failed("Não deu para trocar o áudio", error));
			return;
		}
		case "pause":
			await controller
				?.update({ kind: "paused", paused: action.paused })
				.catch((error: unknown) => failed("Não deu para pausar", error));
			return;
		case "stop":
			await controller?.stop();
			return;
	}
}
