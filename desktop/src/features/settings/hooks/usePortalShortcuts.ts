import { useEffect, useState } from "react";
import {
	onShortcutsStatus,
	type ShortcutsStatus,
	shortcutsStatus,
} from "@/lib/tauri/commands";

/** No Linux, com o compositor entregando os atalhos: o que ele aceitou. Senão, `null`. */
export function usePortalShortcuts(): ShortcutsStatus | null {
	const [status, setStatus] = useState<ShortcutsStatus | null>(null);

	useEffect(() => {
		let alive = true;
		let unlisten: (() => void) | null = null;
		void onShortcutsStatus((next) => alive && setStatus(next)).then((off) => {
			if (alive) unlisten = off;
			else off();
		});
		shortcutsStatus()
			.then((next) => alive && setStatus((current) => current ?? next))
			.catch(() => {});
		return () => {
			alive = false;
			unlisten?.();
		};
	}, []);

	return status?.backend === "portal" ? status : null;
}
