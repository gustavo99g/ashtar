import { type PointerEvent, useEffect, useRef, useState } from "react";
import { cn } from "@/lib/utils";
import { clock, type Selection } from "../model/clip";

/*
 * A linha do tempo do editor de clipes (quadro "Clipes — editor"): as miniaturas do rascunho, o
 * trecho com borda dourada e as duas alças (como a onda dos sons, `Waveform.tsx`), a agulha de onde
 * o vídeo está e as marcas de 30 em 30 s. Clicar fora das alças pula o vídeo para ali. As setas
 * movem a alça em foco 0,1 s (com Shift, 1 s).
 */

/** Quantas miniaturas a faixa tem. */
export const THUMBS = 10;

export function ClipTimeline({
	durationMs,
	selection,
	onMove,
	playheadMs,
	onSeek,
	thumbnails,
	disabled,
}: {
	durationMs: number;
	selection?: Selection;
	onMove?: (edge: "start" | "end", ms: number) => void;
	playheadMs?: number;
	onSeek?: (ms: number) => void;
	thumbnails?: (string | null)[];
	disabled?: boolean;
}) {
	const box = useRef<HTMLDivElement>(null);
	const dragging = useRef<"start" | "end" | null>(null);
	const ratio = (ms: number) =>
		durationMs > 0 ? Math.min(1, Math.max(0, ms / durationMs)) : 0;

	function at(event: PointerEvent): number {
		const rect = box.current?.getBoundingClientRect();
		if (!rect || rect.width === 0) return 0;
		return ((event.clientX - rect.left) / rect.width) * durationMs;
	}

	function grab(edge: "start" | "end") {
		return (event: PointerEvent<HTMLButtonElement>) => {
			event.stopPropagation();
			dragging.current = edge;
			event.currentTarget.setPointerCapture(event.pointerId);
		};
	}

	const ticks = [];
	for (let ms = 0; ms <= durationMs; ms += 30_000) ticks.push(ms);

	return (
		<div className="flex flex-col gap-1.5">
			<div
				ref={box}
				className={cn(
					"relative h-16 overflow-hidden rounded-lg border border-border bg-background",
					!disabled && onSeek && "cursor-pointer",
				)}
				onPointerDown={(event) => {
					if (!disabled && onSeek) onSeek(at(event));
				}}
				onPointerMove={(event) => {
					if (dragging.current) onMove?.(dragging.current, at(event));
				}}
				onPointerUp={() => {
					dragging.current = null;
				}}
			>
				<div aria-hidden="true" className="absolute inset-0 flex">
					{Array.from({ length: THUMBS }, (_, index) => {
						const image = thumbnails?.[index];
						return (
							<span
								// biome-ignore lint/suspicious/noArrayIndexKey: as miniaturas são fixas.
								key={index}
								className={cn(
									"h-full flex-1 border-r border-background/60 bg-secondary bg-cover bg-center",
									disabled && "animate-pulse",
								)}
								style={image ? { backgroundImage: `url(${image})` } : undefined}
							/>
						);
					})}
				</div>
				{selection && (
					<>
						<span
							aria-hidden="true"
							className="pointer-events-none absolute inset-y-0 left-0 bg-background/70"
							style={{ width: `${ratio(selection.start) * 100}%` }}
						/>
						<span
							aria-hidden="true"
							className="pointer-events-none absolute inset-y-0 right-0 bg-background/70"
							style={{ width: `${(1 - ratio(selection.end)) * 100}%` }}
						/>
						<span
							aria-hidden="true"
							className="pointer-events-none absolute inset-y-0 border-y-2 border-gold"
							style={{
								left: `${ratio(selection.start) * 100}%`,
								right: `${(1 - ratio(selection.end)) * 100}%`,
							}}
						/>
					</>
				)}
				{playheadMs !== undefined && (
					<span
						aria-hidden="true"
						className="pointer-events-none absolute inset-y-0 w-0.5 -translate-x-1/2 bg-foreground"
						style={{ left: `${ratio(playheadMs) * 100}%` }}
					/>
				)}
				{selection &&
					onMove &&
					(["start", "end"] as const).map((edge) => {
						const ms = edge === "start" ? selection.start : selection.end;
						return (
							<button
								key={edge}
								type="button"
								disabled={disabled}
								aria-label={edge === "start" ? "Início do clipe" : "Fim do clipe"}
								aria-valuetext={clock(ms)}
								onPointerDown={grab(edge)}
								onKeyDown={(event) => {
									const step = event.shiftKey ? 1000 : 100;
									if (event.key === "ArrowLeft") {
										event.preventDefault();
										onMove(edge, ms - step);
									}
									if (event.key === "ArrowRight") {
										event.preventDefault();
										onMove(edge, ms + step);
									}
								}}
								className="absolute inset-y-0 w-3 -translate-x-1/2 cursor-ew-resize touch-none rounded-sm bg-gold focus-visible:outline-2 focus-visible:outline-focus"
								style={{ left: `${ratio(ms) * 100}%` }}
							/>
						);
					})}
			</div>
			<div
				aria-hidden="true"
				className="relative h-4 font-mono text-[11px] text-muted-foreground"
			>
				{ticks.map((ms) => (
					<span
						key={ms}
						className="absolute -translate-x-1/2 first:translate-x-0 last:-translate-x-full"
						style={{ left: `${ratio(ms) * 100}%` }}
					>
						{clock(ms)}
					</span>
				))}
			</div>
		</div>
	);
}

/**
 * As miniaturas do rascunho: um `<video>` escondido pula para [`THUMBS`] pontos e desenha cada
 * quadro pequeno. Sem CORS ou sem vídeo, fica sem (a faixa cinza).
 */
export function useThumbnails(
	url: string | undefined,
	durationMs: number,
): (string | null)[] {
	const [thumbs, setThumbs] = useState<(string | null)[]>([]);
	useEffect(() => {
		if (!url || durationMs <= 0) return;
		let alive = true;
		const video = document.createElement("video");
		video.crossOrigin = "anonymous";
		video.muted = true;
		video.preload = "auto";
		const canvas = document.createElement("canvas");
		canvas.width = 160;
		canvas.height = 90;
		const context = canvas.getContext("2d");

		const seek = (seconds: number) =>
			new Promise<void>((resolve, reject) => {
				const done = () => {
					video.removeEventListener("seeked", done);
					video.removeEventListener("error", fail);
					resolve();
				};
				const fail = () => {
					video.removeEventListener("seeked", done);
					reject(new Error("vídeo"));
				};
				video.addEventListener("seeked", done);
				video.addEventListener("error", fail);
				video.currentTime = seconds;
			});

		(async () => {
			await new Promise<void>((resolve, reject) => {
				video.addEventListener("loadeddata", () => resolve(), { once: true });
				video.addEventListener("error", () => reject(new Error("vídeo")), {
					once: true,
				});
				video.src = url;
			});
			const found: (string | null)[] = [];
			for (let index = 0; index < THUMBS && alive; index++) {
				await seek(((index + 0.5) / THUMBS) * (durationMs / 1000));
				try {
					context?.drawImage(video, 0, 0, canvas.width, canvas.height);
					found.push(canvas.toDataURL("image/jpeg", 0.6));
				} catch {
					found.push(null);
				}
				if (alive) setThumbs([...found]);
			}
		})().catch(() => {});

		return () => {
			alive = false;
			video.removeAttribute("src");
			video.load();
		};
	}, [url, durationMs]);
	return thumbs;
}
