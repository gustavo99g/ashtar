import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useOptionalMe } from "@/features/identity";
import { useSettingsStore } from "@/features/settings";
import { ClipButton } from "../components/ClipButton";
import { requestClip } from "../request";

vi.mock("@/features/identity", async (importOriginal) => ({
	...(await importOriginal<typeof import("@/features/identity")>()),
	useOptionalMe: vi.fn(),
}));
vi.mock("../request", () => ({ requestClip: vi.fn(async () => true) }));

function allow(can: boolean) {
	vi.mocked(useOptionalMe).mockReturnValue({
		can_create_clips: can,
	} as ReturnType<typeof useOptionalMe>);
}

beforeEach(() => {
	vi.clearAllMocks();
	useSettingsStore.setState({ clipSeconds: 60 });
});
afterEach(cleanup);

describe("ClipButton", () => {
	it("some sem a permissão", () => {
		allow(false);
		const { container } = render(<ClipButton streamerId="bia" />);
		expect(container).toBeEmptyDOMElement();
	});

	it("clipa na duração escolhida e confirma no botão", async () => {
		allow(true);
		render(<ClipButton streamerId="bia" />);
		fireEvent.click(screen.getByRole("button", { name: "Clipar os últimos 1 min" }));
		expect(requestClip).toHaveBeenCalledWith("bia", 60, undefined, undefined);
		expect(await screen.findByRole("status")).toHaveTextContent("Clipe pedido");
	});

	it("na tela do aparelho, o pedido leva o aparelho", () => {
		allow(true);
		render(<ClipButton streamerId="bia" deviceId="odin" />);
		fireEvent.click(screen.getByRole("button", { name: "Clipar os últimos 1 min" }));
		expect(requestClip).toHaveBeenCalledWith("bia", 60, undefined, "odin");
	});

	it("a recusa não mostra o pedido", async () => {
		allow(true);
		vi.mocked(requestClip).mockResolvedValueOnce(false);
		render(<ClipButton streamerId="bia" />);
		fireEvent.click(screen.getByRole("button", { name: "Clipar os últimos 1 min" }));
		await vi.waitFor(() =>
			expect(screen.getByRole("button", { name: /Clipar os últimos/ })).toBeEnabled(),
		);
		expect(screen.queryByRole("status")).toBeNull();
	});
});
