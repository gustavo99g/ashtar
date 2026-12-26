import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useOptionalMe, useSession } from "@/features/identity";
import { type Clip, discardClip, getClip, getClipDraft, listClipDrafts } from "@/lib/api";
import { ClipEditorHost } from "../components/ClipEditor";
import { DraftsButton } from "../components/DraftsButton";
import { publishDraft } from "../publish";
import {
	closeClipEditor,
	openClipEditor,
	setClipProgress,
	useClipEditorStore,
} from "../stores/editorStore";

vi.mock("@/components/ui/toast", () => ({ toast: { add: vi.fn() } }));
vi.mock("@/features/chat", () => ({
	usePeople: () => ({ data: [{ id: "bia", nick: "bia", display_name: "Bia" }] }),
}));
vi.mock("@/features/identity", async (importOriginal) => ({
	...(await importOriginal<typeof import("@/features/identity")>()),
	useOptionalMe: vi.fn(),
	useSession: vi.fn(),
}));
vi.mock("@/lib/api", async (importOriginal) => ({
	...(await importOriginal<typeof import("@/lib/api")>()),
	getClip: vi.fn(),
	getClipDraft: vi.fn(),
	listClipDrafts: vi.fn(),
	discardClip: vi.fn(),
}));
vi.mock("../publish", () => ({
	publishDraft: vi.fn(),
	frameOf: vi.fn(async () => null),
}));

const NOW = Date.now() / 1000;

function clip(patch: Partial<Clip> = {}): Clip {
	return {
		id: "c1",
		clipper_id: "ana",
		streamer_id: "bia",
		seconds: 120,
		status: "uploading",
		reason: null,
		message_id: null,
		device_id: null,
		title: null,
		duration_ms: null,
		draft_until: null,
		requested_at: Math.floor(NOW) - 240,
		...patch,
	};
}

function renderHost(ui = <ClipEditorHost />) {
	return render(
		<QueryClientProvider
			client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
		>
			{ui}
		</QueryClientProvider>,
	);
}

/** O `<video>` do jsdom não carrega: o teste diz a duração e solta o evento. */
function loadVideo(seconds: number) {
	const video = document.querySelector("video");
	if (!video) throw new Error("sem vídeo");
	Object.defineProperty(video, "duration", { value: seconds, configurable: true });
	fireEvent(video, new Event("loadedmetadata"));
	return video;
}

beforeEach(() => {
	vi.clearAllMocks();
	vi.mocked(useSession).mockReturnValue({ status: "connected" } as ReturnType<
		typeof useSession
	>);
	vi.mocked(useOptionalMe).mockReturnValue({
		can_create_clips: true,
	} as ReturnType<typeof useOptionalMe>);
	vi.mocked(getClipDraft).mockResolvedValue({ url: "https://ashtar.test/rascunho.mp4" });
	vi.mocked(listClipDrafts).mockResolvedValue([]);
	closeClipEditor();
	useClipEditorStore.setState({ progress: {} });
});
afterEach(cleanup);

describe("o editor de clipes", () => {
	it("mostra os 2 min chegando e já deixa escrever o título", async () => {
		vi.mocked(getClip).mockResolvedValue(clip());
		openClipEditor("c1");
		setClipProgress("c1", { received: 52 * 1024 ** 2, total: 81 * 1024 ** 2 });
		renderHost();
		expect(
			await screen.findByText("Recebendo os últimos 2 min da transmissão de Bia"),
		).toBeInTheDocument();
		expect(screen.getByText("64% · 52 de 81 MB")).toBeInTheDocument();
		expect(screen.getByRole("button", { name: "Publicar no #clipes" })).toBeDisabled();
		fireEvent.change(screen.getByRole("textbox", { name: "Título do clipe" }), {
			target: { value: "o clutch" },
		});
		expect(screen.getByRole("textbox", { name: "Título do clipe" })).toHaveValue(
			"o clutch",
		);
		expect(screen.getByText(/clipado há 4 min/)).toBeInTheDocument();
	});

	it("com o rascunho, sugere os últimos 30 s, move a alça e publica o trecho", async () => {
		vi.mocked(getClip).mockResolvedValue(
			clip({ status: "draft", duration_ms: 120_000, draft_until: NOW + 23 * 3600 + 60 }),
		);
		vi.mocked(publishDraft).mockResolvedValue(clip({ status: "ready" }));
		openClipEditor("c1");
		renderHost();
		await vi.waitFor(() => expect(document.querySelector("video")).not.toBeNull());
		expect(screen.getByText(/rascunho só seu, some em 23 h/)).toBeInTheDocument();
		act(() => {
			loadVideo(120);
		});
		expect(screen.getByText(/início 1:30 · fim 2:00/)).toBeInTheDocument();

		const start = screen.getByRole("button", { name: "Início do clipe" });
		for (let i = 0; i < 15; i++) fireEvent.keyDown(start, { key: "ArrowLeft" });
		fireEvent.keyDown(start, { key: "ArrowLeft", shiftKey: true });
		expect(screen.getByText(/início 1:27 · fim 2:00/)).toBeInTheDocument();

		fireEvent.change(screen.getByRole("textbox", { name: "Título do clipe" }), {
			target: { value: "o clutch" },
		});
		fireEvent.click(screen.getByRole("button", { name: "Publicar no #clipes" }));
		await vi.waitFor(() => expect(publishDraft).toHaveBeenCalled());
		expect(vi.mocked(publishDraft).mock.calls[0][0]).toMatchObject({
			selection: { start: 87_500, end: 120_000 },
			title: "o clutch",
		});
		await vi.waitFor(() => expect(useClipEditorStore.getState().openId).toBeNull());
	});

	it("uma falha ao publicar fica no editor", async () => {
		vi.mocked(getClip).mockResolvedValue(clip({ status: "draft", duration_ms: 60_000 }));
		vi.mocked(publishDraft).mockRejectedValue(new Error("o envio do clipe caiu"));
		openClipEditor("c1");
		renderHost();
		await vi.waitFor(() => expect(document.querySelector("video")).not.toBeNull());
		act(() => {
			loadVideo(60);
		});
		fireEvent.click(screen.getByRole("button", { name: "Publicar no #clipes" }));
		expect(await screen.findByRole("alert")).toHaveTextContent("o envio do clipe caiu");
		expect(useClipEditorStore.getState().openId).toBe("c1");
	});

	it("descartar pede confirmação", async () => {
		vi.mocked(getClip).mockResolvedValue(clip({ status: "draft", duration_ms: 60_000 }));
		vi.mocked(discardClip).mockResolvedValue(clip({ status: "discarded" }));
		openClipEditor("c1");
		renderHost();
		fireEvent.click(await screen.findByRole("button", { name: "Descartar" }));
		expect(discardClip).not.toHaveBeenCalled();
		fireEvent.click(screen.getByRole("button", { name: "Descartar de vez?" }));
		await vi.waitFor(() => expect(discardClip).toHaveBeenCalledWith("c1"));
		await vi.waitFor(() => expect(useClipEditorStore.getState().openId).toBeNull());
	});

	it("o clipe que falhou mostra o motivo", async () => {
		vi.mocked(getClip).mockResolvedValue(
			clip({ status: "failed", reason: "A transmissão acabou." }),
		);
		openClipEditor("c1");
		renderHost();
		expect(await screen.findByRole("alert")).toHaveTextContent("A transmissão acabou.");
		expect(screen.queryByRole("button", { name: "Publicar no #clipes" })).toBeNull();
	});
});

describe("os rascunhos no #clipes", () => {
	it("sem rascunho, não aparece", async () => {
		const { container } = renderHost(<DraftsButton />);
		await Promise.resolve();
		expect(container).toBeEmptyDOMElement();
	});

	it("lista os rascunhos e abre o editor", async () => {
		vi.mocked(listClipDrafts).mockResolvedValue([
			clip({ status: "draft", duration_ms: 120_000, draft_until: NOW + 21 * 3600 + 60 }),
			clip({ id: "c2", status: "uploading" }),
		]);
		setClipProgress("c2", { received: 64, total: 100 });
		renderHost(<DraftsButton />);
		fireEvent.click(await screen.findByRole("button", { name: /Rascunhos/ }));
		expect(await screen.findByText("Seus rascunhos")).toBeInTheDocument();
		expect(screen.getByText("some em 21 h")).toBeInTheDocument();
		expect(screen.getByText("chegando do PC de Bia… 64%")).toBeInTheDocument();
		fireEvent.click(
			screen.getAllByRole("button", { name: "Editar o clipe da transmissão de Bia" })[0],
		);
		expect(useClipEditorStore.getState().openId).toBe("c1");
	});
});
