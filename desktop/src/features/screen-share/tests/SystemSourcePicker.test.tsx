import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
	type CaptureSource,
	listShareAudioApps,
	pickCaptureSource,
} from "@/lib/tauri/commands";
import { fakeShareController } from "@/test/fakeShareController";
import type { ShareRequest } from "../model/controller";
import { SystemSourcePicker } from "../components/SystemSourcePicker";

vi.mock("@/lib/tauri/commands", () => ({
	listShareAudioApps: vi.fn(),
	pickCaptureSource: vi.fn(),
}));

const picked: CaptureSource = {
	source: { kind: "window", id: 1 },
	title: "Spotify",
	processId: 40,
	icon: null,
	monitor: null,
	minimized: false,
};

beforeEach(() => {
	vi.mocked(listShareAudioApps).mockResolvedValue([
		{ processId: 50, name: "Brave" },
	]);
});

async function share(source: CaptureSource, option?: string) {
	vi.mocked(pickCaptureSource).mockResolvedValue(source);
	const controller = fakeShareController();
	render(
		<SystemSourcePicker
			controller={controller}
			channelName="Sala"
			open
			mode="start"
			onClose={() => {}}
		/>,
	);
	if (option) {
		await userEvent.click(await screen.findByRole("radio", { name: option }));
	}
	await userEvent.click(
		screen.getByRole("button", { name: "Escolher o que mostrar" }),
	);
	await waitFor(() => expect(controller.start).toHaveBeenCalled());
	return (controller.start.mock.calls as unknown[][])[0][0] as ShareRequest;
}

describe("SystemSourcePicker", () => {
	it("o áudio é o da janela escolhida, sem a pessoa mexer", async () => {
		expect((await share(picked)).audio).toEqual({
			mode: "application",
			processId: 40,
		});
	});

	it("numa tela, ou sem saber de quem é a janela, vai o som de tudo", async () => {
		expect((await share({ ...picked, processId: null })).audio).toEqual({
			mode: "system",
		});
	});

	it("o programa escolhido na lista vale mais que a janela", async () => {
		expect((await share(picked, "Só Brave")).audio).toEqual({
			mode: "application",
			processId: 50,
		});
	});
});
