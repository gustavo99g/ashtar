import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useOptionalMe } from "@/features/identity";
import type { Clip } from "@/lib/api";
import { ClipButton } from "../components/ClipButton";
import { requestClip } from "../request";
import { closeClipEditor, useClipEditorStore } from "../stores/editorStore";

vi.mock("@/features/identity", async (importOriginal) => ({
	...(await importOriginal<typeof import("@/features/identity")>()),
	useOptionalMe: vi.fn(),
}));
vi.mock("../request", () => ({ requestClip: vi.fn() }));

const CLIP = { id: "c1", status: "requested" } as Clip;

function allow(can: boolean) {
	vi.mocked(useOptionalMe).mockReturnValue({
		can_create_clips: can,
	} as ReturnType<typeof useOptionalMe>);
}

function wrap(children: ReactNode) {
	return (
		<QueryClientProvider client={new QueryClient()}>{children}</QueryClientProvider>
	);
}

beforeEach(() => {
	vi.clearAllMocks();
	vi.mocked(requestClip).mockResolvedValue(CLIP);
	closeClipEditor();
});
afterEach(cleanup);

describe("ClipButton", () => {
	it("some sem a permissão", () => {
		allow(false);
		const { container } = render(wrap(<ClipButton streamerId="bia" />));
		expect(container).toBeEmptyDOMElement();
	});

	it("pede os 2 min e abre o editor", async () => {
		allow(true);
		render(wrap(<ClipButton streamerId="bia" />));
		fireEvent.click(screen.getByRole("button", { name: "Clipar os últimos 2 min" }));
		expect(requestClip).toHaveBeenCalledWith("bia", undefined, undefined);
		await vi.waitFor(() => expect(useClipEditorStore.getState().openId).toBe("c1"));
	});

	it("na tela do aparelho, o pedido leva o aparelho", () => {
		allow(true);
		render(wrap(<ClipButton streamerId="bia" deviceId="odin" />));
		fireEvent.click(screen.getByRole("button", { name: "Clipar os últimos 2 min" }));
		expect(requestClip).toHaveBeenCalledWith("bia", undefined, "odin");
	});

	it("a recusa não abre o editor", async () => {
		allow(true);
		vi.mocked(requestClip).mockResolvedValueOnce(null);
		render(wrap(<ClipButton streamerId="bia" />));
		fireEvent.click(screen.getByRole("button", { name: "Clipar os últimos 2 min" }));
		await vi.waitFor(() =>
			expect(screen.getByRole("button", { name: "Clipar os últimos 2 min" })).toBeEnabled(),
		);
		expect(useClipEditorStore.getState().openId).toBeNull();
	});
});
