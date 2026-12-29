import { useQueryClient } from "@tanstack/react-query";
import { ClapperboardIcon } from "lucide-react";
import { useState } from "react";
import { useOptionalMe } from "@/features/identity";
import { cn } from "@/lib/utils";
import { rememberClip } from "../queries";
import { requestClip } from "../request";
import { openClipEditor } from "../stores/editorStore";

/** O mesmo visual dos outros botões da transmissão em foco (`FocusTools.tsx`). */
const TOOL_BUTTON =
	"flex h-9 shrink-0 items-center justify-center gap-1.5 rounded-lg bg-rail/85 text-foreground hover:bg-secondary disabled:opacity-60 [&_svg]:size-4";

/**
 * O Clipar da transmissão em foco (ADR 0040 e a emenda do editor): pede os últimos 2 min e abre o
 * editor na hora, que mostra o vídeo chegando e depois as alças para escolher o trecho. Só aparece
 * para quem tem "Clipar transmissões". Na tela de um aparelho (`deviceId`), o pedido vai para ele.
 */
export function ClipButton({
	streamerId,
	deviceId,
}: {
	streamerId: string;
	deviceId?: string;
}) {
	const allowed = useOptionalMe()?.can_create_clips ?? false;
	const queryClient = useQueryClient();
	const [sending, setSending] = useState(false);

	if (!allowed) return null;

	const clip = async () => {
		setSending(true);
		const created = await requestClip(streamerId, undefined, deviceId);
		setSending(false);
		if (!created) return;
		rememberClip(queryClient, created);
		openClipEditor(created.id);
	};

	return (
		<button
			type="button"
			aria-label="Clipar os últimos 2 min"
			title="Clipar os últimos 2 min e escolher o trecho"
			disabled={sending}
			onClick={() => void clip()}
			className={cn(TOOL_BUTTON, "px-2.5 text-[13px] font-semibold")}
		>
			<ClapperboardIcon aria-hidden="true" />
			<span>Clipar</span>
		</button>
	);
}
