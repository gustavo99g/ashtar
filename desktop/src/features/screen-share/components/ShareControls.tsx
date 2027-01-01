/**
 * Qualidade, áudio, nivelador e cursor da transmissão no ar: os mesmos no popover do botão e no
 * painel completo. `compact` encurta os rótulos do áudio e tira a descrição do preset, para caber no
 * popover.
 */
import { Segmented, SegmentedItem } from "@/components/ui/segmented";
import {
	Select,
	SelectContent,
	SelectItem,
	SelectTrigger,
	SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import type { Quality } from "@/lib/tauri/commands";
import { isLinux } from "@/lib/platform";
import { cn } from "@/lib/utils";
import { useAudioApps } from "../hooks/useAudioApps";
import type { AudioChoice, useShareControls } from "../hooks/useShareControls";
import type { ScreenShareState } from "../model/controller";
import { QUALITY_ORDER, QUALITY_PRESETS } from "../model/presets";

type ActiveState = Extract<ScreenShareState, { status: "active" }>;

const AUDIO_LABELS: Record<AudioChoice, string> = {
	off: "Sem áudio",
	application: "Do aplicativo",
	system: "Do sistema",
};

const AUDIO_SHORT: Record<AudioChoice, string> = {
	off: "Sem áudio",
	application: "Aplicativo",
	system: "Sistema",
};

export function ShareControls({
	state,
	controls,
	compact = false,
}: {
	state: ActiveState;
	controls: ReturnType<typeof useShareControls>;
	compact?: boolean;
}) {
	const { apply, busy, audioChoices, audioMode } = controls;
	const labels = compact ? AUDIO_SHORT : AUDIO_LABELS;
	return (
		<div className={compact ? "flex flex-col gap-3" : "grid grid-cols-2 gap-6"}>
			{state.link === "lost" && (
				<p
					role="status"
					className={cn(
						"text-xs leading-normal text-warning-text",
						!compact && "col-span-2",
					)}
				>
					A conexão da transmissão caiu. Quem assiste vê a tela parada enquanto
					ela volta.
				</p>
			)}
			<section className="flex flex-col gap-2">
				<ControlLabel>Qualidade</ControlLabel>
				<Segmented
					aria-label="Qualidade"
					value={state.quality}
					onValueChange={(next) =>
						void apply({ kind: "quality", quality: next as Quality })
					}
				>
					{QUALITY_ORDER.map((value) => (
						<SegmentedItem key={value} value={value}>
							{QUALITY_PRESETS[value].label}
						</SegmentedItem>
					))}
				</Segmented>
				{!compact && (
					<span className="text-xs leading-normal text-muted-foreground">
						{QUALITY_PRESETS[state.quality].description}
					</span>
				)}
				{!compact && <CursorSwitch state={state} controls={controls} />}
			</section>
			<section className="flex flex-col gap-2">
				<ControlLabel>Áudio</ControlLabel>
				{isLinux() ? (
					<ProgramAudio state={state} controls={controls} />
				) : (
					<Segmented
						aria-label="Áudio"
						value={state.audioMode.mode}
						onValueChange={(next) =>
							void apply({
								kind: "audio",
								audio: audioMode(next as AudioChoice),
							})
						}
					>
						{audioChoices.map((choice) => (
							<SegmentedItem key={choice} value={choice}>
								{labels[choice]}
							</SegmentedItem>
						))}
					</Segmented>
				)}
				{state.audio === "lost" && (
					<span className="text-xs leading-normal text-warning-text">
						O áudio caiu. Escolha de novo para religar.
					</span>
				)}
				<ShareSwitch
					label="Nivelar o volume"
					checked={state.leveler}
					// Sem áudio não há o que nivelar; a escolha fica guardada para quando ele voltar.
					disabled={busy || state.audioMode.mode === "off"}
					onChange={(enabled) => void apply({ kind: "leveler", enabled })}
				/>
			</section>
			{compact && <CursorSwitch state={state} controls={controls} />}
			{busy && <span className="sr-only">Ajustando…</span>}
		</div>
	);
}

/**
 * O áudio no Linux: o da janela escolhida, quando o compositor diz de que programa ela é, e o de
 * cada programa tocando som.
 */
function ProgramAudio({
	state,
	controls,
}: {
	state: ActiveState;
	controls: ReturnType<typeof useShareControls>;
}) {
	const mode = state.audioMode;
	const own = state.source.processId;
	const apps = useAudioApps(
		true,
		mode.mode === "application" ? mode.processId : null,
	);
	const options = [
		{ value: "off", label: "Sem áudio" },
		{ value: "system", label: "Todo o sistema" },
		...(own === null
			? []
			: [{ value: String(own), label: "Da janela escolhida" }]),
		...apps
			.filter((app) => app.processId !== own)
			.map((app) => ({
				value: String(app.processId),
				label: `Só ${app.name}`,
			})),
	];
	return (
		<>
			<Select
				items={options}
				value={mode.mode === "application" ? String(mode.processId) : mode.mode}
				onValueChange={(next) => {
					if (!next) return;
					void controls.apply({
						kind: "audio",
						audio:
							next === "off" || next === "system"
								? { mode: next }
								: { mode: "application", processId: Number(next) },
					});
				}}
			>
				<SelectTrigger aria-label="Áudio">
					<SelectValue />
				</SelectTrigger>
				<SelectContent>
					{options.map((option) => (
						<SelectItem
							key={option.value}
							value={option.value}
							label={option.label}
						>
							{option.label}
						</SelectItem>
					))}
				</SelectContent>
			</Select>
			<span className="text-xs leading-normal text-muted-foreground">
				Um programa aparece aqui quando está tocando som.
			</span>
		</>
	);
}

function CursorSwitch({
	state,
	controls,
}: {
	state: ActiveState;
	controls: ReturnType<typeof useShareControls>;
}) {
	// No Linux o cursor vem desenhado pelo compositor: só dá para escolher antes de começar.
	if (isLinux()) return null;
	return (
		<ShareSwitch
			label="Mostrar o cursor"
			checked={state.cursor}
			disabled={controls.busy}
			onChange={(enabled) => void controls.apply({ kind: "cursor", enabled })}
		/>
	);
}

function ShareSwitch({
	label,
	checked,
	disabled,
	onChange,
}: {
	label: string;
	checked: boolean;
	disabled: boolean;
	onChange: (enabled: boolean) => void;
}) {
	return (
		<label className="flex cursor-pointer items-center gap-2.5">
			<Switch
				variant="blue"
				checked={checked}
				disabled={disabled}
				onCheckedChange={onChange}
			/>
			<span className="text-sm text-foreground">{label}</span>
		</label>
	);
}

export function ControlLabel({ children }: { children: string }) {
	return (
		<span className="text-xs font-bold tracking-[0.06em] text-muted-foreground uppercase">
			{children}
		</span>
	);
}
