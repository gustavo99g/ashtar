import { describe, expect, it, vi } from "vitest";
import { openMicrophone } from "../model/entryMicrophone";

describe("openMicrophone", () => {
	it("quem mutou enquanto o microfone abria entra mutado", async () => {
		let muted = false;
		const setMicrophoneEnabled = vi.fn(async (enabled: boolean) => {
			if (enabled) muted = true;
		});
		await openMicrophone({ setMicrophoneEnabled }, () => muted);
		expect(setMicrophoneEnabled.mock.calls).toEqual([[true], [false]]);
	});

	it("sem mutar no meio, o microfone fica aberto", async () => {
		const setMicrophoneEnabled = vi.fn(async () => {});
		await openMicrophone({ setMicrophoneEnabled }, () => false);
		expect(setMicrophoneEnabled.mock.calls).toEqual([[true]]);
	});
});
