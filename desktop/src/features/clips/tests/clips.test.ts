import { QueryClient } from "@tanstack/react-query";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { toast } from "@/components/ui/toast";
import { chatKeys } from "@/features/chat";
import { identityKeys } from "@/features/identity";
import {
	ApiError,
	type Clip,
	createClip,
	failClip,
	finishClip,
	getClipDraft,
	publishClip,
	startClipPublish,
	startClipUpload,
	uploadFile,
} from "@/lib/api";
import {
	clipCut,
	clipDiscard,
	clipTrim,
	clipUpload,
} from "@/lib/tauri/commands";
import {
	base64Blob,
	clipLabel,
	clippedLabel,
	clock,
	expiresLabel,
	failureReason,
	formatGigabytes,
	lengthLabel,
	moveEdge,
	requestErrorMessage,
	suggestedSelection,
} from "../model/clip";
import { publishDraft } from "../publish";
import { clipKeys, rememberClip } from "../queries";
import { handleClipsRealtime } from "../realtime";
import { requestClip } from "../request";
import {
	closeClipEditor,
	openClipEditor,
	useClipEditorStore,
} from "../stores/editorStore";
import { produceClip } from "../streamer";

vi.mock("@/components/ui/toast", () => ({ toast: { add: vi.fn() } }));
vi.mock("@/lib/api", async (importOriginal) => ({
	...(await importOriginal<typeof import("@/lib/api")>()),
	createClip: vi.fn(),
	startClipUpload: vi.fn(),
	finishClip: vi.fn(),
	failClip: vi.fn(),
	uploadFile: vi.fn(),
	getClipDraft: vi.fn(),
	startClipPublish: vi.fn(),
	publishClip: vi.fn(),
}));
vi.mock("@/lib/tauri/commands", async (importOriginal) => ({
	...(await importOriginal<typeof import("@/lib/tauri/commands")>()),
	clipCut: vi.fn(),
	clipUpload: vi.fn(),
	clipDiscard: vi.fn(),
	clipTrim: vi.fn(),
}));

function clip(patch: Partial<Clip> = {}): Clip {
	return {
		id: "c1",
		clipper_id: "ana",
		streamer_id: "bia",
		seconds: 60,
		status: "requested",
		reason: null,
		message_id: null,
		device_id: null,
		title: null,
		duration_ms: null,
		draft_until: null,
		requested_at: 0,
		...patch,
	};
}

const CUT = {
	path: "/tmp/ashtar-clipes/1-saida/0.mp4",
	size: 1000,
	width: 1920,
	height: 1080,
	durationMs: 61_000,
	cover: btoa("jpeg"),
};

function queryClient(me: string): QueryClient {
	const client = new QueryClient();
	client.setQueryData(identityKeys.me(), { user: { id: me } });
	client.setQueryData(chatKeys.people(), [
		{ id: "ana", nick: "ana", display_name: "Ana Clara" },
	]);
	return client;
}

beforeEach(() => {
	vi.clearAllMocks();
	vi.mocked(startClipUpload).mockResolvedValue({
		clip: clip({ status: "uploading" }),
		url: "https://r2.example/put",
		max_bytes: 250 * 1024 * 1024,
	});
	vi.mocked(clipCut).mockResolvedValue(CUT);
	vi.mocked(uploadFile).mockResolvedValue({ id: "capa" } as never);
	vi.mocked(clipUpload).mockResolvedValue(undefined);
	vi.mocked(clipDiscard).mockResolvedValue(undefined);
	vi.mocked(finishClip).mockResolvedValue(clip({ status: "ready" }));
	vi.mocked(failClip).mockResolvedValue(clip({ status: "failed" }));
	vi.mocked(getClipDraft).mockResolvedValue({ url: "https://ashtar.test/rascunho" });
	vi.mocked(clipTrim).mockResolvedValue({
		path: "/tmp/ashtar-clipes/1-saida/1.mp4",
		size: 5000,
		width: 1920,
		height: 1080,
		durationMs: 35_000,
	});
	vi.mocked(startClipPublish).mockResolvedValue({
		clip: clip({ status: "publishing" }),
		url: "https://r2.example/trecho",
		max_bytes: 250 * 1024 * 1024,
	});
	vi.mocked(publishClip).mockResolvedValue(clip({ status: "ready" }));
	closeClipEditor();
	useClipEditorStore.setState({ progress: {} });
});

describe("o modelo dos clipes", () => {
	it("dá nome às durações", () => {
		expect([30, 60, 120].map(clipLabel)).toEqual(["30 s", "1 min", "2 min"]);
	});

	it("explica as recusas da API", () => {
		const error = (kind: string) =>
			new ApiError({ kind: kind as never, status: 429, message: "x" });
		expect(requestErrorMessage(error("too_many_clips"))).toMatch(/Muitos clipes/);
		expect(requestErrorMessage(error("clips_full"))).toMatch(/cheio/);
		expect(requestErrorMessage(error("conflict"))).toBe("x");
		expect(requestErrorMessage("?")).toMatch(/Tente de novo/);
	});

	it("leva o motivo da falha", () => {
		expect(failureReason(new Error("o R2 recusou o clipe (403)"))).toBe(
			"o R2 recusou o clipe (403)",
		);
		expect(failureReason(null)).toBe("Não deu para fazer o clipe.");
	});

	it("mostra os tempos do editor", () => {
		expect(clock(62_400)).toBe("1:02");
		expect(clock(0)).toBe("0:00");
		expect(lengthLabel(35_000)).toBe("35 s");
		expect(lengthLabel(8_540)).toBe("8,5 s");
		expect(lengthLabel(65_000)).toBe("1:05");
		const now = 1_000_000_000;
		expect(expiresLabel(now / 1000 + 23 * 3600 + 120, now)).toBe("some em 23 h");
		expect(expiresLabel(now / 1000 + 40 * 60, now)).toBe("some em 40 min");
		expect(expiresLabel(null, now)).toBeNull();
		expect(clippedLabel(now / 1000 - 20, now)).toBe("clipado agora");
		expect(clippedLabel(now / 1000 - 4 * 60, now)).toBe("clipado há 4 min");
		expect(clippedLabel(now / 1000 - 2 * 3600, now)).toBe("clipado há 2 h");
	});

	it("sugere os últimos 30 s e as alças não se cruzam", () => {
		expect(suggestedSelection(120_000)).toEqual({ start: 90_000, end: 120_000 });
		expect(suggestedSelection(20_000)).toEqual({ start: 0, end: 20_000 });
		const selection = { start: 47_000, end: 82_000 };
		expect(moveEdge(selection, "start", 81_500, 120_000)).toEqual({
			start: 81_000,
			end: 82_000,
		});
		expect(moveEdge(selection, "end", 200_000, 120_000)).toEqual({
			start: 47_000,
			end: 120_000,
		});
		expect(moveEdge(selection, "start", -5, 120_000)).toEqual({
			start: 0,
			end: 82_000,
		});
		expect(moveEdge(selection, "end", 10_000, 120_000)).toEqual({
			start: 47_000,
			end: 48_000,
		});
	});

	it("converte base64 e mostra GB com vírgula", async () => {
		const blob = base64Blob(btoa("abc"), "image/jpeg");
		expect(blob.type).toBe("image/jpeg");
		expect(await blob.text()).toBe("abc");
		expect(formatGigabytes(1.5 * 1024 ** 3)).toBe("1,5 GB");
	});
});

describe("pedir o clipe", () => {
	it("pede sempre os últimos 2 min", async () => {
		const created = clip();
		vi.mocked(createClip).mockResolvedValue(created);
		expect(await requestClip("bia", "de Bia")).toBe(created);
		expect(createClip).toHaveBeenCalledWith({ streamer_id: "bia", seconds: 120 });
		expect(toast.add).toHaveBeenCalledWith(
			expect.objectContaining({ title: "Clipando 2 min de Bia" }),
		);
	});

	it("na tela de um aparelho, manda o aparelho", async () => {
		vi.mocked(createClip).mockResolvedValue(clip({ device_id: "odin" }));
		expect(await requestClip("bia", undefined, "odin")).not.toBeNull();
		expect(createClip).toHaveBeenCalledWith({
			streamer_id: "bia",
			seconds: 120,
			device_id: "odin",
		});
	});

	it("uma recusa vira o aviso", async () => {
		vi.mocked(createClip).mockRejectedValue(
			new ApiError({ kind: "too_many_clips", status: 429, message: "x" }),
		);
		expect(await requestClip("bia")).toBeNull();
		expect(toast.add).toHaveBeenCalledWith(
			expect.objectContaining({ title: "Não deu para clipar" }),
		);
	});
});

describe("publicar o trecho", () => {
	const selection = { start: 47_000, end: 82_000 };

	it("corta, sobe a capa e o trecho e publica com o título", async () => {
		const steps: string[] = [];
		const done = await publishDraft({
			clip: clip({ status: "draft" }),
			selection,
			title: "  o clutch  ",
			cover: new Blob(["jpeg"], { type: "image/jpeg" }),
			onStep: (step) => steps.push(step),
		});
		expect(done.status).toBe("ready");
		expect(getClipDraft).toHaveBeenCalledWith("c1");
		expect(clipTrim).toHaveBeenCalledWith("https://ashtar.test/rascunho", 47_000, 82_000);
		expect(startClipPublish).toHaveBeenCalledWith("c1");
		expect(clipUpload).toHaveBeenCalledWith(
			"/tmp/ashtar-clipes/1-saida/1.mp4",
			"https://r2.example/trecho",
		);
		expect(publishClip).toHaveBeenCalledWith("c1", {
			width: 1920,
			height: 1080,
			duration_ms: 35_000,
			thumbnail: "capa",
			title: "o clutch",
		});
		expect(steps).toEqual(["cutting", "sending", "posting"]);
	});

	it("sem título e sem capa, publica mesmo assim", async () => {
		await publishDraft({ clip: clip({ status: "draft" }), selection, title: " ", cover: null });
		expect(uploadFile).not.toHaveBeenCalled();
		expect(publishClip).toHaveBeenCalledWith("c1", {
			width: 1920,
			height: 1080,
			duration_ms: 35_000,
			thumbnail: undefined,
		});
	});

	it("uma falha no envio apaga o corte e volta o erro", async () => {
		vi.mocked(clipUpload).mockRejectedValue({ message: "o envio do clipe caiu" });
		await expect(
			publishDraft({ clip: clip({ status: "draft" }), selection, title: "", cover: null }),
		).rejects.toEqual({ message: "o envio do clipe caiu" });
		expect(publishClip).not.toHaveBeenCalled();
		expect(clipDiscard).toHaveBeenCalledWith("/tmp/ashtar-clipes/1-saida/1.mp4");
	});

	it("um trecho grande demais não sobe", async () => {
		vi.mocked(clipTrim).mockResolvedValue({
			path: "/tmp/ashtar-clipes/1-saida/1.mp4",
			size: 300 * 1024 * 1024,
			width: 1920,
			height: 1080,
			durationMs: 35_000,
		});
		await expect(
			publishDraft({ clip: clip({ status: "draft" }), selection, title: "", cover: null }),
		).rejects.toThrow(/grande demais/);
		expect(clipUpload).not.toHaveBeenCalled();
	});
});

describe("o lado de quem transmite", () => {
	it("pede o link, corta, sobe a capa e o vídeo e avisa", async () => {
		await produceClip(clip());
		expect(startClipUpload).toHaveBeenCalledWith("c1");
		expect(clipCut).toHaveBeenCalledWith(60);
		expect(uploadFile).toHaveBeenCalledWith(
			expect.any(Blob),
			expect.objectContaining({ kind: "attachment" }),
		);
		expect(clipUpload).toHaveBeenCalledWith(CUT.path, "https://r2.example/put");
		expect(finishClip).toHaveBeenCalledWith("c1", {
			width: 1920,
			height: 1080,
			duration_ms: 61_000,
			thumbnail: "capa",
		});
		expect(failClip).not.toHaveBeenCalled();
	});

	it("sem capa, o clipe sai mesmo assim", async () => {
		vi.mocked(uploadFile).mockRejectedValue(new Error("disco cheio"));
		await produceClip(clip());
		expect(finishClip).toHaveBeenCalledWith(
			"c1",
			expect.objectContaining({ thumbnail: undefined }),
		);
	});

	it("um corte que falha avisa a API com o motivo", async () => {
		vi.mocked(clipCut).mockRejectedValue({
			kind: "Internal",
			message: "ainda não há vídeo guardado desta transmissão",
		});
		await produceClip(clip());
		expect(clipUpload).not.toHaveBeenCalled();
		expect(failClip).toHaveBeenCalledWith("c1", {
			reason: "ainda não há vídeo guardado desta transmissão",
		});
	});

	it("grande demais não sobe e o arquivo sai", async () => {
		vi.mocked(clipCut).mockResolvedValue({ ...CUT, size: 300 * 1024 * 1024 });
		await produceClip(clip());
		expect(clipUpload).not.toHaveBeenCalled();
		expect(clipDiscard).toHaveBeenCalledWith(CUT.path);
		expect(failClip).toHaveBeenCalledWith("c1", {
			reason: "O clipe ficou grande demais.",
		});
	});

	it("dois pedidos esperam um ao outro", async () => {
		let release: () => void = () => {};
		vi.mocked(clipCut).mockImplementationOnce(
			() => new Promise((resolve) => (release = () => resolve(CUT))),
		);
		const first = produceClip(clip({ id: "c1" }));
		const second = produceClip(clip({ id: "c2" }));
		await vi.waitFor(() => expect(clipCut).toHaveBeenCalledTimes(1));
		release();
		await Promise.all([first, second]);
		expect(clipCut).toHaveBeenCalledTimes(2);
		expect(finishClip).toHaveBeenNthCalledWith(1, "c1", expect.anything());
		expect(finishClip).toHaveBeenNthCalledWith(2, "c2", expect.anything());
	});
});

describe("os eventos dos clipes", () => {
	it("quem transmite corta e fica sabendo quem clipou", async () => {
		handleClipsRealtime({ type: "clip.requested", clip: clip() }, queryClient("bia"));
		await vi.waitFor(() => expect(finishClip).toHaveBeenCalled());
		expect(toast.add).toHaveBeenCalledWith(
			expect.objectContaining({ title: "Ana Clara clipou sua transmissão" }),
		);
	});

	it("o clipe da tela do aparelho o app não corta, mas avisa", async () => {
		handleClipsRealtime(
			{ type: "clip.requested", clip: clip({ device_id: "odin" }) },
			queryClient("bia"),
		);
		await Promise.resolve();
		expect(startClipUpload).not.toHaveBeenCalled();
		expect(clipCut).not.toHaveBeenCalled();
		expect(toast.add).toHaveBeenCalledWith(
			expect.objectContaining({ title: "Ana Clara clipou sua transmissão" }),
		);
	});

	it("o próprio clipe não avisa quem transmite", () => {
		handleClipsRealtime(
			{ type: "clip.requested", clip: clip({ clipper_id: "bia" }) },
			queryClient("bia"),
		);
		expect(toast.add).not.toHaveBeenCalled();
	});

	it("quem clipou vê o rascunho pronto e a falha; quem transmite, não", () => {
		const draft = { type: "clip.updated", clip: clip({ status: "draft" }) } as const;
		handleClipsRealtime(draft, queryClient("bia"));
		expect(toast.add).not.toHaveBeenCalled();
		handleClipsRealtime(draft, queryClient("ana"));
		expect(toast.add).toHaveBeenCalledWith(
			expect.objectContaining({
				title: "Clipe pronto para editar",
				actionProps: expect.objectContaining({ children: "Editar" }),
			}),
		);
		const { actionProps } = vi.mocked(toast.add).mock.calls[0][0] as {
			actionProps: { onClick: () => void };
		};
		actionProps.onClick();
		expect(useClipEditorStore.getState().openId).toBe("c1");
		handleClipsRealtime(
			{
				type: "clip.updated",
				clip: clip({ id: "c2", status: "failed", reason: "A transmissão acabou." }),
			},
			queryClient("ana"),
		);
		expect(toast.add).toHaveBeenLastCalledWith(
			expect.objectContaining({ description: "A transmissão acabou." }),
		);
	});

	it("com o editor aberto no clipe, não avisa", () => {
		openClipEditor("c1");
		handleClipsRealtime(
			{ type: "clip.updated", clip: clip({ status: "draft" }) },
			queryClient("ana"),
		);
		expect(toast.add).not.toHaveBeenCalled();
	});

	it("o progresso do rascunho vai para o editor", () => {
		handleClipsRealtime(
			{ type: "clip.progress", id: "c1", received: 52, total: 81 },
			queryClient("ana"),
		);
		expect(useClipEditorStore.getState().progress.c1).toEqual({
			received: 52,
			total: 81,
		});
	});

	it("a lista de rascunhos acompanha os clipes", () => {
		const client = queryClient("ana");
		client.setQueryData(clipKeys.drafts(), [clip({ id: "velho", status: "draft" })]);
		rememberClip(client, clip({ status: "uploading" }));
		expect(client.getQueryData<Clip[]>(clipKeys.drafts())?.map((c) => c.id)).toEqual([
			"c1",
			"velho",
		]);
		handleClipsRealtime(
			{ type: "clip.updated", clip: clip({ status: "draft" }) },
			client,
		);
		expect(client.getQueryData<Clip[]>(clipKeys.drafts())?.[0].status).toBe("draft");
		handleClipsRealtime(
			{ type: "clip.updated", clip: clip({ status: "ready" }) },
			client,
		);
		expect(client.getQueryData<Clip[]>(clipKeys.drafts())?.map((c) => c.id)).toEqual([
			"velho",
		]);
	});

	it("o dono fica sabendo do espaço cheio", () => {
		handleClipsRealtime(
			{ type: "clips.full", used_bytes: 9 * 1024 ** 3, max_bytes: 9 * 1024 ** 3 },
			queryClient("dono"),
		);
		expect(toast.add).toHaveBeenCalledWith(
			expect.objectContaining({ title: "O espaço dos clipes está cheio" }),
		);
	});
});
