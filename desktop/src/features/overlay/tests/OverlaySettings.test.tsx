import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
	DEFAULT_OVERLAY_PREFS,
	setOverlayAppEnabled,
	setOverlaySettings,
} from "@/lib/tauri/commands";
import { OverlaySettings } from "../components/OverlaySettings";

vi.mock("@/lib/tauri/commands", async () => {
	const real = await vi.importActual<typeof import("@/lib/tauri/commands/overlay")>(
		"@/lib/tauri/commands/overlay",
	);
	return {
		DEFAULT_OVERLAY_PREFS: real.DEFAULT_OVERLAY_PREFS,
		overlaySettings: vi.fn(async () => ({
			...real.DEFAULT_OVERLAY_PREFS,
			apps: [
				{
					exe: "C:\\cs2.exe",
					name: "Counter-Strike 2",
					game: true,
					enabled: true,
					exclusive: false,
					lastSeen: Date.now(),
				},
				{
					exe: "C:\\velho.exe",
					name: "Jogo Velho",
					game: true,
					enabled: true,
					exclusive: true,
					lastSeen: Date.now(),
				},
			],
		})),
		onOverlaySettings: vi.fn(() => Promise.resolve(() => {})),
		setOverlaySettings: vi.fn(async () => {}),
		setOverlayAppEnabled: vi.fn(async () => {}),
		forgetOverlayApp: vi.fn(async () => {}),
		recordShortcuts: vi.fn(async () => {}),
		onShortcutRecorded: vi.fn(() => Promise.resolve(() => {})),
	};
});

function renderSettings() {
	const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
	return render(
		<QueryClientProvider client={client}>
			<OverlaySettings />
		</QueryClientProvider>,
	);
}

describe("Configurações › Overlay", () => {
	beforeEach(() => vi.clearAllMocks());

	it("a chave geral grava as preferências inteiras", async () => {
		const user = userEvent.setup();
		renderSettings();
		await screen.findByText("Counter-Strike 2");
		await user.click(screen.getByRole("switch", { name: "Mostrar o overlay" }));
		expect(setOverlaySettings).toHaveBeenCalledWith({
			...DEFAULT_OVERLAY_PREFS,
			enabled: false,
		});
	});

	it("o canto do cartão de voz na tela de mentira, com os quatro cantos", async () => {
		const user = userEvent.setup();
		renderSettings();
		await screen.findByText("Counter-Strike 2");
		const corners = screen.getByRole("group", { name: "Posição do cartão de voz" });
		expect(within(corners).getAllByRole("button")).toHaveLength(4);
		await user.click(screen.getByRole("button", { name: "Embaixo, à direita" }));
		expect(setOverlaySettings).toHaveBeenCalledWith({
			...DEFAULT_OVERLAY_PREFS,
			corner: "bottomRight",
		});
	});

	it("cada jogo tem a sua chave, e a tela cheia exclusiva avisa", async () => {
		const user = userEvent.setup();
		renderSettings();
		await screen.findByText("Counter-Strike 2");
		expect(screen.getByText(/Tela cheia exclusiva: o overlay não aparece/)).toBeInTheDocument();
		await user.click(screen.getByRole("switch", { name: "Overlay em Counter-Strike 2" }));
		expect(setOverlayAppEnabled).toHaveBeenCalledWith("C:\\cs2.exe", false);
	});
});
