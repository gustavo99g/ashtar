import { CheckIcon, ChevronUpIcon, ClapperboardIcon } from "lucide-react";
import { useEffect, useState } from "react";
import {
	DropdownMenu,
	DropdownMenuContent,
	DropdownMenuItem,
	DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { useOptionalMe } from "@/features/identity";
import { CLIP_SECONDS, type ClipSeconds, useSettingsStore } from "@/features/settings";
import { cn } from "@/lib/utils";
import { clipLabel } from "../model/clip";
import { requestClip } from "../request";

/** O mesmo visual dos outros botões da transmissão em foco (`FocusTools.tsx`). */
const TOOL_BUTTON =
	"flex h-9 shrink-0 items-center justify-center gap-1.5 bg-rail/85 text-foreground hover:bg-secondary disabled:opacity-60 [&_svg]:size-4";

type State = "idle" | "sending" | "sent";

/**
 * O Clipar da transmissão em foco (ADR 0040, decisão 8): o botão pede os últimos segundos na
 * duração escolhida, e a setinha troca a duração (30 s, 1 min, 2 min) e já clipa. Só aparece para
 * quem tem "Clipar transmissões". O "Clipe pedido" fica no próprio botão: um aviso fora do bloco
 * não apareceria em tela cheia. Na tela de um aparelho (`deviceId`), o pedido vai para ele.
 */
export function ClipButton({
	streamerId,
	deviceId,
}: {
	streamerId: string;
	deviceId?: string;
}) {
	const allowed = useOptionalMe()?.can_create_clips ?? false;
	const seconds = useSettingsStore((state) => state.clipSeconds);
	const setSeconds = useSettingsStore((state) => state.setClipSeconds);
	const [state, setState] = useState<State>("idle");

	useEffect(() => {
		if (state !== "sent") return;
		const timer = window.setTimeout(() => setState("idle"), 2500);
		return () => window.clearTimeout(timer);
	}, [state]);

	if (!allowed) return null;

	const clip = async (length: ClipSeconds) => {
		setState("sending");
		const ok = await requestClip(streamerId, length, undefined, deviceId);
		setState(ok ? "sent" : "idle");
	};

	return (
		<div className="flex overflow-hidden rounded-lg">
			<button
				type="button"
				aria-label={`Clipar os últimos ${clipLabel(seconds)}`}
				disabled={state === "sending"}
				onClick={() => void clip(seconds)}
				className={cn(TOOL_BUTTON, "px-2.5 text-[13px] font-semibold")}
			>
				{state === "sent" ? (
					<CheckIcon aria-hidden="true" />
				) : (
					<ClapperboardIcon aria-hidden="true" />
				)}
				<span role={state === "sent" ? "status" : undefined}>
					{state === "sent" ? "Clipe pedido" : `Clipar ${clipLabel(seconds)}`}
				</span>
			</button>
			<DropdownMenu>
				<DropdownMenuTrigger
					aria-label="Duração do clipe"
					disabled={state === "sending"}
					className={cn(TOOL_BUTTON, "w-7 border-l border-border")}
				>
					<ChevronUpIcon aria-hidden="true" />
				</DropdownMenuTrigger>
				<DropdownMenuContent side="top" align="end" className="w-[170px]">
					{CLIP_SECONDS.map((length) => (
						<DropdownMenuItem
							key={length}
							onClick={() => {
								setSeconds(length);
								void clip(length);
							}}
						>
							Clipar {clipLabel(length)}
							{length === seconds && (
								<CheckIcon aria-hidden="true" className="ml-auto size-4" />
							)}
						</DropdownMenuItem>
					))}
				</DropdownMenuContent>
			</DropdownMenu>
		</div>
	);
}
