/**
 * O seletor no Linux. No Wayland o app não enxerga as janelas dos outros: aqui se escolhem a
 * qualidade, o áudio e o cursor, e quem mostra as janelas e telas é o diálogo do sistema, que abre
 * em seguida. O "Trocar fonte" vai direto para o diálogo.
 */
import { XIcon } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import {
	Dialog,
	DialogClose,
	DialogContent,
	DialogDescription,
	DialogTitle,
} from "@/components/ui/dialog";
import {
	type AudioApp,
	type AudioMode,
	listShareAudioApps,
	pickCaptureSource,
	type Quality,
} from "@/lib/tauri/commands";
import { cn } from "@/lib/utils";
import type { ScreenShareController } from "../model/controller";
import {
	changeSource,
	type PickerMode,
	startShare,
	usePickerStore,
} from "../stores/pickerStore";
import { useShareDefaults } from "../stores/shareDefaultsStore";
import { QualityChoice, SectionLabel } from "./QualityChoice";

/** De quanto em quanto tempo a lista dos programas tocando som é lida. */
const APPS_REFRESH_MS = 2000;

type AudioChoice = "system" | "off" | { processId: number };

interface Props {
	controller: ScreenShareController;
	channelName: string;
	open: boolean;
	mode: PickerMode;
	onClose: () => void;
}

export function SystemSourcePicker({
	controller,
	channelName,
	open,
	mode,
	onClose,
}: Props) {
	return (
		<Dialog
			open={open}
			onOpenChange={(next) => {
				if (!next) onClose();
			}}
		>
			<DialogContent className="flex max-h-[calc(100%-2rem)] flex-col gap-5 overflow-y-auto rounded-[14px] border-border p-6 sm:max-w-[640px]">
				<header className="flex items-start justify-between gap-4">
					<div className="flex flex-col gap-1">
						<DialogTitle className="text-xl font-bold">
							{mode === "change" ? "Trocar a fonte" : "Compartilhar tela"}
						</DialogTitle>
						<DialogDescription className="text-[13px] leading-normal">
							{mode === "change"
								? `Quem está assistindo em ${channelName} continua na tela.`
								: `A janela ou a tela você escolhe em seguida, no diálogo do sistema.`}
						</DialogDescription>
					</div>
					<DialogClose
						render={
							<Button
								variant="ghost"
								size="icon"
								className="text-muted-foreground"
							/>
						}
						aria-label="Fechar"
					>
						<XIcon className="size-[18px]" />
					</DialogClose>
				</header>
				{mode === "change" ? (
					<ChangeBody controller={controller} onClose={onClose} />
				) : (
					<StartBody controller={controller} onClose={onClose} />
				)}
			</DialogContent>
		</Dialog>
	);
}

function messageOf(error: unknown): string {
	return typeof error === "object" && error !== null && "message" in error
		? String(error.message)
		: String(error);
}

/** Abre o diálogo do sistema uma vez por vez; a resposta só vale com o seletor ainda aberto. */
function usePick(onClose: () => void) {
	const [waiting, setWaiting] = useState(false);
	const [failure, setFailure] = useState<string | null>(null);
	const alive = useRef(true);
	useEffect(() => {
		alive.current = true;
		return () => {
			alive.current = false;
		};
	}, []);

	const pick = useCallback(
		async (
			cursor: boolean,
			use: (
				source: NonNullable<Awaited<ReturnType<typeof pickCaptureSource>>>,
			) => Promise<void> | void,
			cancelled?: () => void,
		) => {
			setWaiting(true);
			setFailure(null);
			try {
				const source = await pickCaptureSource(cursor);
				if (!alive.current) return;
				if (!source) {
					cancelled?.();
					return;
				}
				await use(source);
				onClose();
			} catch (error) {
				if (alive.current) setFailure(messageOf(error));
			} finally {
				if (alive.current) setWaiting(false);
			}
		},
		[onClose],
	);
	return { waiting, failure, pick };
}

function StartBody({
	controller,
	onClose,
}: Pick<Props, "controller" | "onClose">) {
	const defaults = useShareDefaults.getState();
	const last = usePickerStore.getState().lastRequest;
	const [quality, setQuality] = useState<Quality>(defaults.quality);
	const [audio, setAudio] = useState<AudioChoice>(
		defaults.audio === "off" ? "off" : "system",
	);
	const [cursor, setCursor] = useState(last?.cursor ?? true);
	const apps = useAudioApps();
	const { waiting, failure, pick } = usePick(onClose);

	const selectedApp = typeof audio === "object" ? audio.processId : null;
	// O programa escolhido parou de tocar e saiu da lista: ele continua aparecendo até trocar.
	const [chosen, setChosen] = useState<AudioApp | null>(null);
	const listed =
		chosen && !apps.some((app) => app.processId === chosen.processId)
			? [...apps, chosen]
			: apps;

	function share() {
		const mode: AudioMode =
			selectedApp !== null
				? { mode: "application", processId: selectedApp }
				: { mode: audio === "off" ? "off" : "system" };
		void pick(cursor, (source) => {
			void startShare(controller, {
				source: { ...source, processId: selectedApp },
				quality,
				audio: mode,
				cursor,
			});
		});
	}

	return (
		<>
			<div className="grid grid-cols-2 gap-6 border-t border-border pt-4">
				<QualityChoice value={quality} onChange={setQuality} />
				<fieldset className="flex min-w-0 flex-col gap-2.5">
					<legend className="mb-2.5">
						<SectionLabel>Áudio</SectionLabel>
					</legend>
					<AudioOption
						label="Todo o sistema"
						hint="Tudo que toca no computador, menos as vozes da chamada."
						checked={audio === "system"}
						onSelect={() => setAudio("system")}
					/>
					{listed.map((app) => (
						<AudioOption
							key={app.processId}
							label={`Só ${app.name}`}
							checked={selectedApp === app.processId}
							onSelect={() => {
								setChosen(app);
								setAudio({ processId: app.processId });
							}}
						/>
					))}
					<AudioOption
						label="Sem áudio"
						checked={audio === "off"}
						onSelect={() => setAudio("off")}
					/>
					<span className="text-xs leading-[1.45] text-muted-foreground">
						Um programa aparece aqui quando está tocando som.
					</span>
					<label className="mt-1 flex cursor-pointer items-center gap-2.5 border-t border-border pt-3">
						<input
							type="checkbox"
							className="size-4 accent-ring"
							checked={cursor}
							onChange={(event) => setCursor(event.target.checked)}
						/>
						<span className="text-sm font-medium text-foreground">
							Mostrar o cursor
						</span>
					</label>
				</fieldset>
			</div>
			<Footer
				failure={failure}
				waiting={waiting}
				action="Escolher o que mostrar"
				onAction={share}
				onClose={onClose}
			/>
		</>
	);
}

function ChangeBody({
	controller,
	onClose,
}: Pick<Props, "controller" | "onClose">) {
	const { waiting, failure, pick } = usePick(onClose);
	const state = controller.getState();
	const active = state.status === "active" ? state : null;

	const change = useCallback(() => {
		void pick(
			active?.cursor ?? true,
			(source) =>
				changeSource(controller, {
					...source,
					processId: active?.source.processId ?? null,
				}),
			onClose,
		);
	}, [pick, controller, onClose, active?.cursor, active?.source.processId]);

	// O diálogo abre sozinho, uma vez: o `StrictMode` do dev monta duas.
	const asked = useRef(false);
	useEffect(() => {
		if (asked.current) return;
		asked.current = true;
		change();
	}, [change]);

	return (
		<Footer
			failure={failure}
			waiting={waiting}
			action="Escolher de novo"
			onAction={change}
			onClose={onClose}
		/>
	);
}

/** Os programas tocando som, relidos enquanto o seletor está aberto. */
function useAudioApps(): AudioApp[] {
	const [apps, setApps] = useState<AudioApp[]>([]);
	useEffect(() => {
		let cancelled = false;
		let timer: ReturnType<typeof setTimeout> | undefined;
		function load() {
			listShareAudioApps()
				.then((next) => {
					if (!cancelled) setApps(next);
				})
				// Sem a lista, "Todo o sistema" continua valendo.
				.catch(() => {})
				.finally(() => {
					if (!cancelled) timer = setTimeout(load, APPS_REFRESH_MS);
				});
		}
		load();
		return () => {
			cancelled = true;
			clearTimeout(timer);
		};
	}, []);
	return apps;
}

function AudioOption({
	label,
	hint,
	checked,
	onSelect,
}: {
	label: string;
	hint?: string;
	checked: boolean;
	onSelect: () => void;
}) {
	return (
		<label className="flex cursor-pointer items-start gap-2.5">
			<input
				type="radio"
				name="screen-share-audio"
				className="mt-0.5 size-4 accent-ring"
				checked={checked}
				onChange={onSelect}
			/>
			<span className="flex min-w-0 flex-col gap-0.5">
				<span className="truncate text-sm font-medium text-foreground">
					{label}
				</span>
				{hint && (
					<span className="text-xs leading-[1.45] text-muted-foreground">
						{hint}
					</span>
				)}
			</span>
		</label>
	);
}

function Footer({
	failure,
	waiting,
	action,
	onAction,
	onClose,
}: {
	failure: string | null;
	waiting: boolean;
	action: string;
	onAction: () => void;
	onClose: () => void;
}) {
	return (
		<footer className="flex items-center gap-4 border-t border-border pt-4">
			<span
				role={failure ? "alert" : "status"}
				className={cn(
					"min-w-0 flex-1 text-[13px]",
					failure ? "text-destructive" : "text-muted-foreground",
				)}
			>
				{failure ??
					(waiting ? "Esperando a escolha no diálogo do sistema…" : "")}
			</span>
			<Button
				variant="ghost"
				className="h-10 text-sm font-medium"
				onClick={onClose}
			>
				Cancelar
			</Button>
			<Button
				className="h-10 px-[18px] text-sm"
				disabled={waiting}
				onClick={onAction}
			>
				{action}
			</Button>
		</footer>
	);
}
