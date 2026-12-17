/**
 * O clipe pelo atalho global (ADR 0040): a mesma transmissão que o print pega (`screenshot.ts`), a
 * em foco, a assistida ou a própria. Sem nenhuma, numa transmissão de aparelho (que não tem o
 * buffer) ou sem a permissão, o atalho não faz nada.
 */
import type { Room } from "livekit-client";
import { requestClip } from "@/features/clips";
import { isDeviceShareKey, type ScreenShareController } from "@/features/screen-share";
import { useSettingsStore } from "@/features/settings";
import { personName, screenshotTarget } from "./screenshot";
import { useRoomView } from "./stores/roomViewStore";

/** Pede o clipe. Devolve se a API aceitou. */
export async function takeClip(
	room: Room | null,
	controller: ScreenShareController | null,
	allowed: boolean,
): Promise<boolean> {
	if (!room || !allowed) return false;
	const me = room.localParticipant.identity;
	const target = screenshotTarget(
		useRoomView.getState(),
		controller?.getState().status === "active",
		me,
	);
	if (!target) return false;
	const seconds = useSettingsStore.getState().clipSeconds;
	if (target.kind === "own") {
		return requestClip(me, seconds, "da sua transmissão");
	}
	if (isDeviceShareKey(target.ownerId)) return false;
	return requestClip(
		target.ownerId,
		seconds,
		`de ${personName(room, target.ownerId)}`,
	);
}
