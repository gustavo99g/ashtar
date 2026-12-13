import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Gamepad2Icon, MonitorIcon, XIcon } from "lucide-react";
import { type ReactNode, useEffect, useId, useState } from "react";
import { Button } from "@/components/ui/button";
import { Segmented, SegmentedItem } from "@/components/ui/segmented";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
import { toast } from "@/components/ui/toast";
import { lastSeenLabel } from "@/features/activity";
import { OverlayShortcut } from "@/features/settings";
import {
	DEFAULT_OVERLAY_PREFS,
	forgetOverlayApp,
	onOverlaySettings,
	type OverlayCorner,
	type OverlayPrefs,
	type OverlaySettingsView,
	overlaySettings,
	setOverlayAppEnabled,
	setOverlaySettings,
} from "@/lib/tauri/commands";

/*
 * Configurações › Overlay (quadro "Configurações — Overlay", ADR 0039, decisão 21): a chave geral,
 * o atalho, o canto do cartão de voz, todos ou só quem fala, a opacidade, o aviso de mudo, as
 * notificações e a lista de jogos e aplicativos onde o overlay já abriu, cada um com a sua chave.
 * Tudo fica no Rust (`overlay.json`), que é quem decide mostrar.
 */

export const overlayKeys = { settings: ["overlay", "settings"] as const };

function failed(error: unknown): void {
	toast.add({
		title: "Não deu para salvar",
		description:
			typeof error === "object" && error !== null && "message" in error
				? String(error.message)
				: "Tente de novo em instantes.",
		data: { tone: "error" },
	});
}

function prefsOf(settings: OverlaySettingsView): OverlayPrefs {
	return {
		enabled: settings.enabled,
		fullscreenApps: settings.fullscreenApps,
		corner: settings.corner,
		onlySpeaking: settings.onlySpeaking,
		opacity: settings.opacity,
		mutedWarning: settings.mutedWarning,
		notifications: settings.notifications,
		mentionsOnly: settings.mentionsOnly,
		showText: settings.showText,
		cards: settings.cards,
	};
}

export function OverlaySettings() {
	const client = useQueryClient();
	const { data } = useQuery({
		queryKey: overlayKeys.settings,
		queryFn: overlaySettings,
	});

	// O overlay também grava (o lugar dos cartões fixados): a tela acompanha.
	useEffect(() => {
		const stop = onOverlaySettings((settings) =>
			client.setQueryData(overlayKeys.settings, settings),
		);
		return () => void stop.then((unlisten) => unlisten());
	}, [client]);

	/** Muda o cache na hora e confirma com o Rust; um erro desfaz. */
	async function change(
		patch: (settings: OverlaySettingsView) => OverlaySettingsView,
		save: (next: OverlaySettingsView) => Promise<unknown>,
	) {
		const before = client.getQueryData<OverlaySettingsView>(
			overlayKeys.settings,
		);
		if (!before) return;
		const next = patch(before);
		client.setQueryData(overlayKeys.settings, next);
		try {
			await save(next);
		} catch (error) {
			client.setQueryData(overlayKeys.settings, before);
			failed(error);
		}
	}

	function setPref<K extends keyof OverlayPrefs>(key: K, value: OverlayPrefs[K]) {
		void change(
			(settings) => ({ ...settings, [key]: value }),
			(next) => setOverlaySettings(prefsOf(next)),
		);
	}

	// A opacidade enquanto arrasta: grava só ao soltar.
	const [opacity, setOpacity] = useState<number | null>(null);
	const prefs = data ?? { ...DEFAULT_OVERLAY_PREFS, apps: [] };
	const off = !prefs.enabled;

	return (
		<div className="flex w-full flex-col gap-7 py-20 pr-28 pl-32">
			<div className="flex flex-col gap-1.5">
				<h1 className="text-[22px] leading-tight font-bold text-foreground">
					Overlay
				</h1>
				<span className="text-[13px] text-muted-foreground">
					Aparece por cima de jogos em tela cheia sem bordas e de aplicativos em
					tela cheia. Em tela cheia exclusiva ele não aparece. Não entra no jogo:
					para o anticheat, é uma janela qualquer.
				</span>
			</div>

			<Group title="Geral">
				<Row
					title="Mostrar o overlay"
					description="Com a sala, quem fala, a sua transmissão e as notificações por cima do jogo. Fica fora da sua transmissão e dos prints."
				>
					<Switch
						aria-label="Mostrar o overlay"
						checked={prefs.enabled}
						onCheckedChange={(next) => setPref("enabled", next)}
					/>
				</Row>
				<Row
					title="Abrir o overlay"
					description="Com o overlay aberto, o mouse e o teclado vão para ele. Esc volta ao jogo."
				>
					<OverlayShortcut />
				</Row>
				<Row
					title="Também em aplicativos em tela cheia"
					description="Um vídeo no navegador, um filme, um emulador. Desligado, só nos jogos reconhecidos."
				>
					<Switch
						aria-label="Também em aplicativos em tela cheia"
						disabled={off}
						checked={prefs.fullscreenApps}
						onCheckedChange={(next) => setPref("fullscreenApps", next)}
					/>
				</Row>
			</Group>

			<Group title="Cartão de voz">
				<Row title="Canto">
					<Segmented
						aria-label="Canto do cartão de voz"
						value={prefs.corner}
						onValueChange={(next) => setPref("corner", next as OverlayCorner)}
					>
						<SegmentedItem value="topLeft">Em cima à esquerda</SegmentedItem>
						<SegmentedItem value="topRight">Em cima à direita</SegmentedItem>
						<SegmentedItem value="bottomLeft">Embaixo à esquerda</SegmentedItem>
					</Segmented>
				</Row>
				<Row title="Quem aparece">
					<Segmented
						aria-label="Quem aparece no cartão de voz"
						value={prefs.onlySpeaking ? "speaking" : "all"}
						onValueChange={(next) => setPref("onlySpeaking", next === "speaking")}
					>
						<SegmentedItem value="all">Todos</SegmentedItem>
						<SegmentedItem value="speaking">Só quem fala</SegmentedItem>
					</Segmented>
				</Row>
				<Row
					title="Opacidade dos cartões"
					description="O fundo dos cartões por cima do jogo."
				>
					<span className="flex w-56 items-center gap-3">
						<Slider
							aria-label="Opacidade dos cartões"
							min={0}
							max={100}
							step={5}
							value={opacity ?? prefs.opacity}
							onValueChange={(value) => setOpacity(value as number)}
							onValueCommitted={(value) => {
								setOpacity(null);
								setPref("opacity", value as number);
							}}
						/>
						<span className="w-10 text-right text-xs text-muted-foreground tabular-nums">
							{opacity ?? prefs.opacity}%
						</span>
					</span>
				</Row>
				<Row
					title="Aviso de mudo"
					description="“Você está mudo” quando você fala com o microfone desativado."
				>
					<Switch
						aria-label="Aviso de mudo"
						checked={prefs.mutedWarning}
						onCheckedChange={(next) => setPref("mutedWarning", next)}
					/>
				</Row>
			</Group>

			<Group title="Notificações">
				<Row
					title="Notificações no overlay"
					description="No jogo, a mensagem aparece embaixo à direita em vez do aviso do canto. A ligação continua no aviso de sempre."
				>
					<Switch
						aria-label="Notificações no overlay"
						checked={prefs.notifications}
						onCheckedChange={(next) => setPref("notifications", next)}
					/>
				</Row>
				<Row
					title="Só menções e conversas privadas"
					description="Desligado, também quem começou a transmitir."
				>
					<Switch
						aria-label="Só menções e conversas privadas"
						disabled={!prefs.notifications}
						checked={prefs.mentionsOnly}
						onCheckedChange={(next) => setPref("mentionsOnly", next)}
					/>
				</Row>
				<Row
					title="Mostrar o texto"
					description="Desligado, só quem mandou e onde: bom para transmitir sem expor a conversa."
				>
					<Switch
						aria-label="Mostrar o texto da mensagem"
						disabled={!prefs.notifications}
						checked={prefs.showText}
						onCheckedChange={(next) => setPref("showText", next)}
					/>
				</Row>
			</Group>

			<Group title="Jogos e aplicativos">
				{prefs.apps.length === 0 && (
					<span className="block px-4 py-5 text-[13px] text-muted-foreground">
						O overlay ainda não abriu em nenhum jogo. Abra um jogo reconhecido em
						Atividade, ou um aplicativo em tela cheia.
					</span>
				)}
				{prefs.apps.map((app) => (
					<div key={app.exe} className="flex items-center gap-3 px-4 py-2.5">
						<span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-secondary text-muted-foreground">
							{app.game ? (
								<Gamepad2Icon aria-hidden="true" className="size-4" />
							) : (
								<MonitorIcon aria-hidden="true" className="size-4" />
							)}
						</span>
						<span className="flex min-w-0 flex-1 flex-col gap-px">
							<span className="truncate text-sm font-medium text-foreground">
								{app.name}
							</span>
							<span className="truncate text-xs text-muted-foreground">
								{app.exclusive
									? "Tela cheia exclusiva: o overlay não aparece. Use sem bordas no jogo."
									: `${app.game ? "Jogo" : "Aplicativo em tela cheia"} · última vez ${lastSeenLabel(app.lastSeen, Date.now())}`}
							</span>
						</span>
						<Switch
							aria-label={`Overlay em ${app.name}`}
							checked={app.enabled}
							onCheckedChange={(enabled) =>
								void change(
									(settings) => ({
										...settings,
										apps: settings.apps.map((known) =>
											known.exe === app.exe ? { ...known, enabled } : known,
										),
									}),
									() => setOverlayAppEnabled(app.exe, enabled),
								)
							}
						/>
						<Button
							variant="ghost"
							size="icon-sm"
							aria-label={`Tirar ${app.name} da lista`}
							title="Tirar da lista"
							onClick={() =>
								void change(
									(settings) => ({
										...settings,
										apps: settings.apps.filter((known) => known.exe !== app.exe),
									}),
									() => forgetOverlayApp(app.exe),
								)
							}
						>
							<XIcon aria-hidden="true" />
						</Button>
					</div>
				))}
			</Group>
		</div>
	);
}

function Row({
	title,
	description,
	children,
}: {
	title: string;
	description?: string;
	children: ReactNode;
}) {
	return (
		<div className="flex items-center gap-4 px-4 py-3.5">
			<span className="flex min-w-0 flex-1 flex-col gap-0.5">
				<span className="text-sm font-medium text-foreground">{title}</span>
				{description && (
					<span className="text-xs text-muted-foreground">{description}</span>
				)}
			</span>
			{children}
		</div>
	);
}

function Group({ title, children }: { title: string; children: ReactNode }) {
	const id = useId();
	return (
		<section aria-labelledby={id} className="flex flex-col gap-3">
			<h2
				id={id}
				className="text-xs leading-tight font-bold tracking-[0.06em] text-muted-foreground uppercase"
			>
				{title}
			</h2>
			<div className="rounded-[10px] border border-border bg-card [&>*+*]:border-t [&>*+*]:border-border">
				{children}
			</div>
		</section>
	);
}
