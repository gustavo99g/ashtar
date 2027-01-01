import { isLinux } from "@/lib/platform";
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

	function setPref<K extends keyof OverlayPrefs>(
		key: K,
		value: OverlayPrefs[K],
	) {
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
		<div className="flex w-full flex-col gap-7 py-14 pr-16 pl-16">
			<div className="flex flex-col gap-1.5">
				<h1 className="text-[22px] leading-tight font-bold text-foreground">
					Overlay
				</h1>
				<span className="text-[13px] text-muted-foreground">
					{isLinux()
						? "Aparece por cima de jogos em tela cheia. Numa transmissão da tela inteira, quem assiste também vê o overlay, a não ser que o compositor o esconda (no Umbriel, uma layer_rule com block_capture)."
						: "Aparece por cima de jogos em tela cheia sem bordas. Em tela cheia exclusiva ele não aparece."}
				</span>
			</div>

			<div className="grid grid-cols-1 items-start gap-7 xl:grid-cols-2">
				<div className="flex flex-col gap-7">
					<Group title="Geral">
						<Row title="Mostrar o overlay nos jogos">
							<Switch
								aria-label="Mostrar o overlay"
								checked={prefs.enabled}
								onCheckedChange={(next) => setPref("enabled", next)}
							/>
						</Row>
						<Row
							title="Atalho para abrir"
							description="Abre os cartões e libera o mouse. Aperte de novo ou Esc para voltar ao jogo."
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

					<Group title="No jogo">
						<Row
							title="Posição do cartão de voz"
							description="As notificações ficam sempre embaixo, à direita."
						>
							<CornerPicker
								value={prefs.corner}
								onChange={(next) => setPref("corner", next)}
							/>
						</Row>
						<Row
							title="Cartão de voz"
							description="Só quem fala: o cartão some quando todo mundo fica quieto."
						>
							<Segmented
								aria-label="Cartão de voz"
								value={prefs.onlySpeaking ? "speaking" : "all"}
								onValueChange={(next) =>
									setPref("onlySpeaking", next === "speaking")
								}
							>
								<SegmentedItem value="all">Todos da sala</SegmentedItem>
								<SegmentedItem value="speaking">Só quem fala</SegmentedItem>
							</Segmented>
						</Row>
						<Row
							title="Opacidade"
							description="Quanto o jogo aparece por trás dos cartões."
						>
							<span className="flex w-52 items-center gap-2.5">
								<Slider
									aria-label="Opacidade"
									min={20}
									max={100}
									step={5}
									value={opacity ?? prefs.opacity}
									onValueChange={(value) => setOpacity(value as number)}
									onValueCommitted={(value) => {
										setOpacity(null);
										setPref("opacity", value as number);
									}}
								/>
								<span className="w-9 font-mono text-xs text-foreground tabular-nums">
									{opacity ?? prefs.opacity}%
								</span>
							</span>
						</Row>
						<Row
							title="Avisar quando eu falar mutado"
							description="Mostra “Você está mudo” por alguns segundos."
						>
							<Switch
								aria-label="Avisar quando eu falar mutado"
								checked={prefs.mutedWarning}
								onCheckedChange={(next) => setPref("mutedWarning", next)}
							/>
						</Row>
					</Group>
				</div>

				<div className="flex flex-col gap-7">
					<Group title="Notificações">
						<Row
							title="Mensagens dos canais"
							description="E as conversas privadas. A ligação continua no aviso de sempre."
						>
							<Switch
								aria-label="Mensagens dos canais"
								checked={prefs.notifications}
								onCheckedChange={(next) => setPref("notifications", next)}
							/>
						</Row>
						<Row
							title="Só quando me mencionarem"
							description="E nas conversas privadas. Desligado, também quem começou a transmitir."
						>
							<Switch
								aria-label="Só quando me mencionarem"
								disabled={!prefs.notifications}
								checked={prefs.mentionsOnly}
								onCheckedChange={(next) => setPref("mentionsOnly", next)}
							/>
						</Row>
						<Row
							title="Mostrar o texto da mensagem"
							description="Desligado, aparece só quem mandou e em qual canal."
						>
							<Switch
								aria-label="Mostrar o texto da mensagem"
								disabled={!prefs.notifications}
								checked={prefs.showText}
								onCheckedChange={(next) => setPref("showText", next)}
							/>
						</Row>
					</Group>

					<Group title="Jogos" aside="desligue onde o overlay atrapalha">
						{prefs.apps.length === 0 && (
							<span className="block px-4 py-5 text-[13px] text-muted-foreground">
								Os jogos entram aqui quando você abre o overlay neles.
							</span>
						)}
						{prefs.apps.map((app) => (
							<div
								key={app.exe}
								className="flex items-center gap-3 px-4 py-2.5"
							>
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
												apps: settings.apps.filter(
													(known) => known.exe !== app.exe,
												),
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
			</div>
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

function Group({
	title,
	aside,
	children,
}: {
	title: string;
	aside?: string;
	children: ReactNode;
}) {
	const id = useId();
	return (
		<section aria-labelledby={id} className="flex flex-col gap-3">
			<div className="flex items-baseline justify-between gap-3">
				<h2
					id={id}
					className="text-xs leading-tight font-bold tracking-[0.06em] text-muted-foreground uppercase"
				>
					{title}
				</h2>
				{aside && (
					<span className="text-xs text-muted-foreground">{aside}</span>
				)}
			</div>
			<div className="rounded-[10px] border border-border bg-card [&>*+*]:border-t [&>*+*]:border-border">
				{children}
			</div>
		</section>
	);
}

const CORNERS: { id: OverlayCorner; label: string; place: string }[] = [
	{ id: "topLeft", label: "Em cima, à esquerda", place: "top-2 left-2" },
	{ id: "topRight", label: "Em cima, à direita", place: "top-2 right-2" },
	{ id: "bottomLeft", label: "Embaixo, à esquerda", place: "bottom-2 left-2" },
	{ id: "bottomRight", label: "Embaixo, à direita", place: "bottom-2 right-2" },
];

/** O canto do cartão de voz numa tela de mentira, como no quadro. */
function CornerPicker({
	value,
	onChange,
}: {
	value: OverlayCorner;
	onChange: (corner: OverlayCorner) => void;
}) {
	return (
		<div
			role="group"
			aria-label="Posição do cartão de voz"
			className="relative h-[117px] w-52 shrink-0 rounded-lg border border-border-strong bg-background"
		>
			{CORNERS.map((corner) => (
				<button
					key={corner.id}
					type="button"
					aria-label={corner.label}
					aria-pressed={value === corner.id}
					title={corner.label}
					onClick={() => onChange(corner.id)}
					className={`absolute h-7 w-[46px] rounded-[5px] border ${corner.place} ${
						value === corner.id
							? "border-blue-500 bg-primary"
							: "border-dashed border-[#3b4f7a] bg-[#18233d] hover:bg-[#22304e]"
					}`}
				/>
			))}
			<span className="pointer-events-none absolute top-1/2 left-1/2 -translate-1/2 text-[11px] text-foreground-subtle">
				sua tela
			</span>
		</div>
	);
}
