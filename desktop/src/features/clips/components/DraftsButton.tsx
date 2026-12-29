import { ClapperboardIcon } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import {
	Popover,
	PopoverContent,
	PopoverDescription,
	PopoverTitle,
	PopoverTrigger,
} from "@/components/ui/popover";
import { usePeople } from "@/features/chat";
import type { Clip, Person } from "@/lib/api";
import { cn } from "@/lib/utils";
import {
	clippedLabel,
	clock,
	DRAFT_SECONDS,
	expiresLabel,
	isArriving,
} from "../model/clip";
import { useClipDrafts } from "../queries";
import { openClipEditor, useClipProgress } from "../stores/editorStore";

/*
 * Os rascunhos no cabeçalho do #clipes (quadro "Clipes — seus rascunhos"): o botão com quantos
 * são, e a lista de quem clipou, com de quem é a transmissão, quando clipou, quando some (ou
 * quanto já chegou) e Editar. Só aparece com rascunho.
 */
export function DraftsButton() {
	const drafts = useClipDrafts().data ?? [];
	const people = usePeople().data;
	const [open, setOpen] = useState(false);
	if (drafts.length === 0) return null;

	return (
		<Popover open={open} onOpenChange={setOpen}>
			<PopoverTrigger
				className="flex h-8 shrink-0 items-center gap-1.5 rounded-md px-2 text-[13px] font-semibold text-muted-foreground hover:bg-secondary hover:text-foreground data-popup-open:bg-secondary data-popup-open:text-foreground"
			>
				<ClapperboardIcon aria-hidden="true" className="size-4" />
				Rascunhos
				<span className="rounded-full bg-gold px-1.5 text-[11px] font-bold text-gold-foreground">
					{drafts.length}
				</span>
			</PopoverTrigger>
			<PopoverContent align="end" className="w-[min(400px,calc(100vw-2rem))] gap-3">
				<div className="flex flex-col gap-0.5">
					<PopoverTitle className="text-[15px] font-bold">Seus rascunhos</PopoverTitle>
					<PopoverDescription className="text-xs text-muted-foreground">
						Só você vê. O que você não publicar some em 24 h.
					</PopoverDescription>
				</div>
				<ul className="flex flex-col gap-2">
					{drafts.map((clip) => (
						<DraftRow
							key={clip.id}
							clip={clip}
							people={people}
							onEdit={() => {
								setOpen(false);
								openClipEditor(clip.id);
							}}
						/>
					))}
				</ul>
			</PopoverContent>
		</Popover>
	);
}

function DraftRow({
	clip,
	people,
	onEdit,
}: {
	clip: Clip;
	people: Person[] | undefined;
	onEdit: () => void;
}) {
	const progress = useClipProgress(clip.id);
	const person = people?.find((p) => p.id === clip.streamer_id);
	const name = person ? (person.display_name ?? person.nick) : "alguém";
	const now = Date.now();
	const arriving = isArriving(clip);
	const percent =
		progress && progress.total > 0
			? Math.round((progress.received / progress.total) * 100)
			: null;
	const status = arriving
		? `chegando ${clip.device_id ? "do aparelho" : "do PC"} de ${name}…${percent === null ? "" : ` ${percent}%`}`
		: expiresLabel(clip.draft_until, now);

	return (
		<li className="flex items-center gap-3 rounded-lg border border-border bg-background p-2">
			<span className="flex h-10 w-16 shrink-0 items-center justify-center rounded-md bg-secondary font-mono text-xs text-foreground">
				{clock(clip.duration_ms ?? DRAFT_SECONDS * 1000)}
			</span>
			<div className="flex min-w-0 flex-1 flex-col">
				<span className="truncate text-[13px] font-semibold text-foreground">
					Transmissão de {name}
				</span>
				<span className="truncate text-xs text-muted-foreground">
					{clippedLabel(clip.requested_at, now)}
					{status && (
						<>
							{" · "}
							<span className={cn(arriving && "text-gold")}>{status}</span>
						</>
					)}
				</span>
			</div>
			<Button
				type="button"
				size="sm"
				variant="secondary"
				aria-label={`Editar o clipe da transmissão de ${name}`}
				onClick={onEdit}
			>
				Editar
			</Button>
		</li>
	);
}
