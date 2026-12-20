/**
 * O clipe pelo atalho global (ADR 0040): a mesma transmissão que o print pega (`screenshot.ts`), a
 * em foco, a assistida ou a própria. Na tela de um aparelho (o Odin), o pedido vai para ele. Sem
 * nenhuma ou sem a permissão, o atalho não faz nada.
 */
import type { Room } from "livekit-client";
import { requestClip } from "@/features/clips";
import {
	deviceOfShareKey,
	type ScreenShareController,
	shareOwner,
} from "@/features/screen-share";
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
	const owner = shareOwner(target.ownerId);
	const device = deviceOfShareKey(target.ownerId) ?? undefined;
	const whose =
		owner === me && device
			? "da tela do seu aparelho"
			: `de ${personName(room, owner)}`;
	return requestClip(owner, seconds, whose, device);
}
