import { describe, expect, it } from "vitest";
import {
	airTime,
	EMPTY_STATE,
	type OverlayMember,
	parseOverlayAction,
	parseOverlayState,
	showsCard,
	visibleMembers,
} from "../model/state";

function member(id: string, patch: Partial<OverlayMember> = {}): OverlayMember {
	return {
		id,
		nick: id,
		name: id,
		speaking: false,
		micOff: false,
		deafened: false,
		sharing: false,
		isLocal: false,
		...patch,
	};
}

describe("o resumo do overlay", () => {
	it("aceita o resumo com a forma certa e recusa o resto", () => {
		expect(parseOverlayState(EMPTY_STATE)).toEqual(EMPTY_STATE);
		expect(parseOverlayState(null)).toBeNull();
		expect(parseOverlayState({ ...EMPTY_STATE, rooms: "x" })).toBeNull();
		expect(
			parseOverlayState({ ...EMPTY_STATE, voice: { members: "x" } }),
		).toBeNull();
	});

	it("só quem fala: com todo mundo quieto, ninguém", () => {
		const members = [
			member("ana", { speaking: true }),
			member("bia"),
			member("eu", { isLocal: true }),
		];
		expect(visibleMembers(members, false)).toHaveLength(3);
		expect(visibleMembers(members, true).map((m) => m.id)).toEqual(["ana"]);
	});

	it("o tempo no ar", () => {
		expect(airTime(0, 247_000)).toBe("4:07");
		expect(airTime(0, 3_753_000)).toBe("1:02:33");
		expect(airTime(10_000, 0)).toBe("0:00");
	});

	it("no só menções, a transmissão que começou fica de fora", () => {
		const prefs = { notifications: true, mentionsOnly: true };
		expect(showsCard({ kind: "dm" }, prefs)).toBe(true);
		expect(showsCard({ kind: "channel" }, prefs)).toBe(true);
		expect(showsCard({ kind: "stream" }, prefs)).toBe(false);
		expect(showsCard({ kind: "stream" }, { ...prefs, mentionsOnly: false })).toBe(true);
		expect(showsCard({ kind: "dm" }, { ...prefs, notifications: false })).toBe(false);
	});
});

describe("os pedidos do overlay", () => {
	it("aceita os pedidos conhecidos", () => {
		expect(parseOverlayAction({ kind: "mute", muted: true })).toEqual({
			kind: "mute",
			muted: true,
		});
		expect(parseOverlayAction({ kind: "leave", extra: 1 })).toEqual({ kind: "leave" });
		expect(parseOverlayAction({ kind: "join", channelId: "sala" })).toEqual({
			kind: "join",
			channelId: "sala",
		});
		expect(parseOverlayAction({ kind: "share", pid: 42, game: true })).toEqual({
			kind: "share",
			pid: 42,
			game: true,
		});
		const choice = { quality: "motion", audio: "system", cursor: false };
		expect(
			parseOverlayAction({ kind: "share", pid: 42, game: false, choice }),
		).toEqual({ kind: "share", pid: 42, game: false, choice });
		expect(
			parseOverlayAction({
				kind: "share",
				pid: 42,
				choice: { ...choice, audio: "alto" },
			}),
		).toEqual({ kind: "share", pid: 42, game: false });
		expect(parseOverlayAction({ kind: "audio", audio: "system" })).toEqual({
			kind: "audio",
			audio: "system",
		});
	});

	it("recusa o que não tem a forma certa", () => {
		expect(parseOverlayAction({ kind: "mute" })).toBeNull();
		expect(parseOverlayAction({ kind: "join", channelId: "" })).toBeNull();
		expect(parseOverlayAction({ kind: "share", pid: -1 })).toBeNull();
		expect(parseOverlayAction({ kind: "audio", audio: "alto" })).toBeNull();
		expect(parseOverlayAction({ kind: "apagar" })).toBeNull();
		expect(parseOverlayAction("mute")).toBeNull();
	});
});
