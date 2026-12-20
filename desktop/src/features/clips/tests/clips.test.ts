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
	startClipUpload,
	uploadFile,
} from "@/lib/api";
import { clipCut, clipDiscard, clipUpload } from "@/lib/tauri/commands";
import {
	base64Blob,
	clipLabel,
	failureReason,
	formatGigabytes,
	requestErrorMessage,
} from "../model/clip";
import { handleClipsRealtime } from "../realtime";
import { requestClip } from "../request";
import { produceClip } from "../streamer";

vi.mock("@/components/ui/toast", () => ({ toast: { add: vi.fn() } }));
vi.mock("@/lib/api", async (importOriginal) => ({
	...(await importOriginal<typeof import("@/lib/api")>()),
	createClip: vi.fn(),
	startClipUpload: vi.fn(),
	finishClip: vi.fn(),
	failClip: vi.fn(),
	uploadFile: vi.fn(),
}));
vi.mock("@/lib/tauri/commands", async (importOriginal) => ({
	...(await importOriginal<typeof import("@/lib/tauri/commands")>()),
	clipCut: vi.fn(),
	clipUpload: vi.fn(),
	clipDiscard: vi.fn(),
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

	it("converte base64 e mostra GB com vírgula", async () => {
		const blob = base64Blob(btoa("abc"), "image/jpeg");
		expect(blob.type).toBe("image/jpeg");
		expect(await blob.text()).toBe("abc");
		expect(formatGigabytes(1.5 * 1024 ** 3)).toBe("1,5 GB");
	});
});

describe("pedir o clipe", () => {
	it("manda quem transmite e a duração", async () => {
		vi.mocked(createClip).mockResolvedValue(clip());
		expect(await requestClip("bia", 60, "de Bia")).toBe(true);
		expect(createClip).toHaveBeenCalledWith({ streamer_id: "bia", seconds: 60 });
		expect(toast.add).toHaveBeenCalledWith(
			expect.objectContaining({ title: "Clipando 1 min de Bia" }),
		);
	});

	it("na tela de um aparelho, manda o aparelho", async () => {
		vi.mocked(createClip).mockResolvedValue(clip({ device_id: "odin" }));
		expect(await requestClip("bia", 30, undefined, "odin")).toBe(true);
		expect(createClip).toHaveBeenCalledWith({
			streamer_id: "bia",
			seconds: 30,
			device_id: "odin",
		});
	});

	it("uma recusa vira o aviso", async () => {
		vi.mocked(createClip).mockRejectedValue(
			new ApiError({ kind: "too_many_clips", status: 429, message: "x" }),
		);
		expect(await requestClip("bia", 30)).toBe(false);
		expect(toast.add).toHaveBeenCalledWith(
			expect.objectContaining({ title: "Não deu para clipar" }),
		);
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

	it("quem clipou vê o pronto e a falha; quem transmite, não", () => {
		const ready = { type: "clip.updated", clip: clip({ status: "ready" }) } as const;
		handleClipsRealtime(ready, queryClient("bia"));
		expect(toast.add).not.toHaveBeenCalled();
		handleClipsRealtime(ready, queryClient("ana"));
		expect(toast.add).toHaveBeenCalledWith(
			expect.objectContaining({ title: "Clipe pronto" }),
		);
		handleClipsRealtime(
			{
				type: "clip.updated",
				clip: clip({ status: "failed", reason: "A transmissão acabou." }),
			},
			queryClient("ana"),
		);
		expect(toast.add).toHaveBeenLastCalledWith(
			expect.objectContaining({ description: "A transmissão acabou." }),
		);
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
