import { useEffect, useState } from "react";
import { type AudioApp, listShareAudioApps } from "@/lib/tauri/commands";

/** De quanto em quanto tempo a lista dos programas tocando som é lida. */
const REFRESH_MS = 2000;

/** Os nomes já vistos: o programa escolhido pode parar de tocar e sair da lista. */
const names = new Map<number, string>();

/**
 * Os programas tocando som (Linux), relidos enquanto a tela está aberta. O `chosen` fica na lista
 * mesmo em silêncio, até a pessoa trocar.
 */
export function useAudioApps(
	enabled: boolean,
	chosen: number | null,
): AudioApp[] {
	const [apps, setApps] = useState<AudioApp[]>([]);
	useEffect(() => {
		if (!enabled) return;
		let cancelled = false;
		let timer: ReturnType<typeof setTimeout> | undefined;
		function load() {
			listShareAudioApps()
				.then((next) => {
					if (cancelled) return;
					for (const app of next) names.set(app.processId, app.name);
					setApps(next);
				})
				// Sem a lista, "Todo o sistema" continua valendo.
				.catch(() => {})
				.finally(() => {
					if (!cancelled) timer = setTimeout(load, REFRESH_MS);
				});
		}
		load();
		return () => {
			cancelled = true;
			clearTimeout(timer);
		};
	}, [enabled]);
	return chosen === null || apps.some((app) => app.processId === chosen)
		? apps
		: [...apps, { processId: chosen, name: names.get(chosen) ?? "o programa" }];
}
