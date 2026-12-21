import { useQueryClient } from "@tanstack/react-query";
import { PauseIcon, PlayIcon } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import {
	Dialog,
	DialogContent,
	DialogDescription,
	DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { toast } from "@/components/ui/toast";
import { usePeople } from "@/features/chat";
import { type Clip, discardClip, isApiError, type Person } from "@/lib/api";
import { cn } from "@/lib/utils";
import {
	clippedLabel,
	clock,
	DRAFT_SECONDS,
	expiresLabel,
	isArriving,
	lengthLabel,
	megabytesLabel,
	moveEdge,
	requestErrorMessage,
	type Selection,
	suggestedSelection,
	TITLE_MAX,
} from "../model/clip";
import { frameOf, type PublishStep, publishDraft } from "../publish";
import { rememberClip, useClip, useDraftLink } from "../queries";
import {
	closeClipEditor,
	useClipEditorStore,
	useClipProgress,
} from "../stores/editorStore";
import { ClipTimeline, useThumbnails } from "./ClipTimeline";

/*
 * O editor de clipes (quadros "Clipes — editor" e "Clipes — editor recebendo", emenda da ADR
 * 0040). O Clipar abre ele na hora: enquanto os 2 min chegam do PC de quem transmite, a barra
 * mostra o progresso e já dá para escrever o título. Com o rascunho no servidor, o vídeo toca e as
 * alças douradas escolhem o trecho. Publicar corta (sem recodificar), envia ao R2 e posta no
 * #clipes; Fechar guarda o rascunho em Rascunhos; Descartar apaga.
 */

/** O editor aberto, montado uma vez no `App`. */
export function ClipEditorHost() {
	const openId = useClipEditorStore((state) => state.openId);
	return openId ? <ClipEditor key={openId} clipId={openId} /> : null;
}

function nameOf(people: Person[] | undefined, id: string): string {
	const person = people?.find((p) => p.id === id);
	return person ? (person.display_name ?? person.nick) : "alguém";
}

function problemOf(error: unknown): string {
	if (isApiError(error)) return requestErrorMessage(error);
	if (error instanceof Error && error.message) return error.message;
	if (typeof error === "object" && error !== null && "message" in error) {
		return String(error.message);
	}
	return "Tente de novo em instantes.";
}

const STEP_LABEL: Record<PublishStep, string> = {
	cutting: "Cortando…",
	sending: "Enviando…",
	posting: "Publicando…",
};

export function ClipEditor({ clipId }: { clipId: string }) {
	const clip = useClip(clipId);
	const [title, setTitle] = useState("");
	const [step, setStep] = useState<PublishStep | null>(null);
	const [problem, setProblem] = useState<string | null>(null);
	const busy = step !== null;

	return (
		<Dialog
			open
			onOpenChange={(open) => {
				if (!open && !busy) closeClipEditor();
			}}
		>
			<DialogContent className="gap-4 sm:max-w-[880px]">
				<EditorBody
					clip={clip}
					title={title}
					onTitle={setTitle}
					step={step}
					onStep={setStep}
					problem={problem}
					onProblem={setProblem}
				/>
			</DialogContent>
		</Dialog>
	);
}

function EditorBody({
	clip,
	title,
	onTitle,
	step,
	onStep,
	problem,
	onProblem,
}: {
	clip: Clip | undefined;
	title: string;
	onTitle: (title: string) => void;
	step: PublishStep | null;
	onStep: (step: PublishStep | null) => void;
	problem: string | null;
	onProblem: (problem: string | null) => void;
}) {
	const queryClient = useQueryClient();
	const people = usePeople().data;
	const progress = useClipProgress(clip?.id ?? null);
	const ready = clip?.status === "draft" || clip?.status === "publishing";
	const link = useDraftLink(clip?.id ?? "", ready);
	const video = useRef<HTMLVideoElement>(null);
	const relinked = useRef(false);
	const [durationMs, setDurationMs] = useState(0);
	const [selection, setSelection] = useState<Selection | null>(null);
	const [playhead, setPlayhead] = useState(0);
	const [playing, setPlaying] = useState(false);
	const [confirmDiscard, setConfirmDiscard] = useState(false);
	const [, setNow] = useState(() => Date.now());
	const thumbnails = useThumbnails(link.data?.url, durationMs);
	const busy = step !== null;

	// Os "há 4 min" e "some em 23 h" andam sozinhos.
	useEffect(() => {
		const timer = window.setInterval(() => setNow(Date.now()), 30_000);
		return () => window.clearInterval(timer);
	}, []);

	// Tocando: a agulha anda e o vídeo para no fim do trecho.
	useEffect(() => {
		if (!playing) return;
		let frame = 0;
		const tick = () => {
			const element = video.current;
			if (!element) return;
			const ms = element.currentTime * 1000;
			setPlayhead(ms);
			if (selection && ms >= selection.end) {
				element.pause();
				element.currentTime = selection.start / 1000;
				setPlayhead(selection.start);
				setPlaying(false);
				return;
			}
			frame = requestAnimationFrame(tick);
		};
		frame = requestAnimationFrame(tick);
		return () => cancelAnimationFrame(frame);
	}, [playing, selection]);

	if (!clip) {
		return (
			<>
				<DialogTitle>Editar clipe</DialogTitle>
				<DialogDescription>Carregando o rascunho…</DialogDescription>
			</>
		);
	}

	const streamer = nameOf(people, clip.streamer_id);
	const now = Date.now();
	const expires = expiresLabel(clip.draft_until, now);
	const arriving = isArriving(clip);
	const length = selection ? selection.end - selection.start : 0;

	function loaded() {
		const element = video.current;
		if (!element) return;
		const ms = Number.isFinite(element.duration)
			? element.duration * 1000
			: (clip?.duration_ms ?? 0);
		setDurationMs(ms);
		const chosen = selection ?? suggestedSelection(ms);
		setSelection(chosen);
		element.currentTime = chosen.start / 1000;
		setPlayhead(chosen.start);
	}

	function move(edge: "start" | "end", ms: number) {
		if (!selection || durationMs === 0) return;
		const next = moveEdge(selection, edge, ms, durationMs);
		setSelection(next);
		const element = video.current;
		if (element && !playing) {
			// Mostra o quadro da alça que andou.
			const at = edge === "start" ? next.start : next.end;
			element.currentTime = at / 1000;
			setPlayhead(at);
		}
	}

	function seek(ms: number) {
		const element = video.current;
		if (!element) return;
		element.currentTime = ms / 1000;
		setPlayhead(ms);
	}

	function togglePlay() {
		const element = video.current;
		if (!element || !selection) return;
		if (playing) {
			element.pause();
			setPlaying(false);
			return;
		}
		const at = element.currentTime * 1000;
		if (at < selection.start || at >= selection.end - 50) {
			element.currentTime = selection.start / 1000;
		}
		void element.play().then(
			() => setPlaying(true),
			() => setPlaying(false),
		);
	}

	async function publish() {
		if (!clip || !selection || busy) return;
		onProblem(null);
		video.current?.pause();
		setPlaying(false);
		onStep("cutting");
		try {
			const cover = video.current
				? await frameOf(video.current, selection.start / 1000 + 0.05)
				: null;
			const done = await publishDraft({
				clip,
				selection,
				title,
				cover,
				onStep,
			});
			rememberClip(queryClient, done);
			toast.add({
				title: "Clipe publicado",
				description: "Já está no #clipes.",
				data: { tone: "success" },
			});
			onStep(null);
			closeClipEditor();
		} catch (error) {
			onStep(null);
			onProblem(problemOf(error));
		}
	}

	async function discard() {
		if (!clip || busy) return;
		if (!confirmDiscard) {
			setConfirmDiscard(true);
			return;
		}
		try {
			rememberClip(queryClient, await discardClip(clip.id));
			closeClipEditor();
		} catch (error) {
			onProblem(problemOf(error));
		}
	}

	const description = [
		`Transmissão de ${streamer}`,
		clippedLabel(clip.requested_at, now),
		expires ? `rascunho só seu, ${expires}` : "rascunho só seu",
	].join(" · ");

	return (
		<>
			<div className="flex flex-col gap-1">
				<DialogTitle>Editar clipe</DialogTitle>
				<DialogDescription>{description}</DialogDescription>
			</div>

			{arriving ? (
				<Arriving streamer={streamer} progress={progress} />
			) : ready ? (
				<div className="flex flex-col gap-3">
					<div className="relative aspect-video overflow-hidden rounded-xl bg-black">
						{link.data && (
							<video
								ref={video}
								src={link.data.url}
								crossOrigin="anonymous"
								preload="auto"
								playsInline
								onLoadedMetadata={loaded}
								// O link vale 1 h e mora na memória da API: um reinício dela o
								// derruba. Um link novo faz o vídeo voltar.
								onError={() => {
									if (relinked.current) return;
									relinked.current = true;
									void link.refetch();
								}}
								onPause={() => setPlaying(false)}
								className="size-full object-contain"
							>
								<track kind="captions" />
							</video>
						)}
						{link.isError && (
							<p
								role="alert"
								className="absolute inset-0 flex items-center justify-center text-sm text-destructive-text"
							>
								Não deu para abrir o rascunho. Feche e abra de novo.
							</p>
						)}
						{durationMs > 0 && (
							<span className="absolute right-3 bottom-3 rounded-md bg-black/70 px-2 py-1 font-mono text-xs text-white">
								{clock(playhead)} / {clock(durationMs)}
							</span>
						)}
					</div>
					<ClipTimeline
						durationMs={durationMs || DRAFT_SECONDS * 1000}
						selection={selection ?? undefined}
						onMove={move}
						playheadMs={durationMs > 0 ? playhead : undefined}
						onSeek={seek}
						thumbnails={thumbnails}
						disabled={busy || durationMs === 0}
					/>
					<div className="flex items-center gap-3">
						<Button
							type="button"
							size="icon"
							className="rounded-full"
							aria-label={playing ? "Pausar" : "Tocar o trecho"}
							disabled={!selection || busy}
							onClick={togglePlay}
						>
							{playing ? <PauseIcon /> : <PlayIcon />}
						</Button>
						{selection && (
							<span className="font-mono text-xs text-muted-foreground">
								início {clock(selection.start)} · fim {clock(selection.end)} ·
								clipe <span className="text-gold">{lengthLabel(length)}</span>
							</span>
						)}
						<span className="ml-auto text-xs text-muted-foreground">
							Arraste as alças douradas · ← → movem 0,1 s
						</span>
					</div>
				</div>
			) : (
				<Closed clip={clip} />
			)}

			<label className="flex flex-col gap-1.5">
				<span className="text-xs font-bold tracking-[0.06em] text-muted-foreground uppercase">
					Título{" "}
					<span className="font-normal tracking-normal normal-case">
						(opcional)
					</span>
				</span>
				<Input
					aria-label="Título do clipe"
					value={title}
					maxLength={TITLE_MAX}
					disabled={busy || !(arriving || ready)}
					placeholder="o clutch no final"
					onChange={(event) => onTitle(event.target.value)}
					onKeyDown={(event) => {
						if (event.key === "Enter" && ready && selection) {
							event.preventDefault();
							void publish();
						}
					}}
				/>
			</label>

			{problem && (
				<p role="alert" className="text-[13px] text-destructive-text">
					{problem}
				</p>
			)}

			<div className="flex flex-wrap items-center gap-3">
				{(arriving || ready) && (
					<Button
						type="button"
						variant={confirmDiscard ? "danger" : "ghost"}
						className={cn(
							!confirmDiscard && "text-destructive-text hover:text-destructive-text",
						)}
						disabled={busy}
						onClick={() => void discard()}
					>
						{confirmDiscard ? "Descartar de vez?" : "Descartar"}
					</Button>
				)}
				<span className="text-xs text-muted-foreground">
					{arriving
						? "Publicar libera quando o vídeo chegar."
						: ready
							? "Fechar guarda o rascunho em Rascunhos."
							: null}
				</span>
				<div className="ml-auto flex gap-2">
					<Button
						type="button"
						variant="secondary"
						disabled={busy}
						onClick={closeClipEditor}
					>
						Fechar
					</Button>
					{(arriving || ready) && (
						<Button
							type="button"
							disabled={!ready || !selection || busy || length <= 0}
							onClick={() => void publish()}
						>
							{step ? STEP_LABEL[step] : "Publicar no #clipes"}
						</Button>
					)}
				</div>
			</div>
		</>
	);
}

/** Os 2 min chegando do PC (ou do aparelho) de quem transmite. */
function Arriving({
	streamer,
	progress,
}: {
	streamer: string;
	progress: { received: number; total: number } | undefined;
}) {
	const percent =
		progress && progress.total > 0
			? Math.min(100, Math.round((progress.received / progress.total) * 100))
			: null;
	return (
		<div className="flex flex-col gap-3">
			<div className="flex aspect-video flex-col items-center justify-center gap-4 rounded-xl border border-border bg-background px-8 text-center">
				<p className="text-[15px] font-semibold text-foreground">
					Recebendo os últimos 2 min da transmissão de {streamer}
				</p>
				<div
					role="progressbar"
					aria-label="Recebendo o clipe"
					aria-valuemin={0}
					aria-valuemax={100}
					aria-valuenow={percent ?? undefined}
					className="h-2 w-full max-w-md overflow-hidden rounded-full bg-secondary"
				>
					<div
						className={cn(
							"h-full rounded-full bg-gold transition-[width]",
							percent === null && "w-1/4 animate-pulse",
						)}
						style={percent === null ? undefined : { width: `${percent}%` }}
					/>
				</div>
				<p className="font-mono text-xs text-muted-foreground">
					{percent === null || !progress
						? "Esperando a transmissão cortar o clipe…"
						: `${percent}% · ${megabytesLabel(progress.received, progress.total)}`}
				</p>
				<p className="text-xs text-muted-foreground">
					Já pode escrever o título. Se fechar, o clipe continua chegando e fica em
					Rascunhos.
				</p>
			</div>
			<ClipTimeline durationMs={DRAFT_SECONDS * 1000} disabled />
		</div>
	);
}

/** O clipe que não é mais rascunho: publicado, descartado ou que não saiu. */
function Closed({ clip }: { clip: Clip }) {
	const text =
		clip.status === "ready"
			? "Esse clipe já está no #clipes."
			: clip.status === "discarded"
				? (clip.reason ?? "Esse rascunho foi descartado.")
				: (clip.reason ?? "O clipe não saiu. Tente clipar de novo.");
	return (
		<p
			role={clip.status === "failed" ? "alert" : "status"}
			className={cn(
				"rounded-xl border border-border bg-background p-6 text-center text-sm",
				clip.status === "failed" ? "text-destructive-text" : "text-muted-foreground",
			)}
		>
			{text}
		</p>
	);
}
