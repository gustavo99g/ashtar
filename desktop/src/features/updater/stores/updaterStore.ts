/**
 * O estado da atualização no app: a versão que o Rust já baixou, o aviso no canto e o "O que há
 * de novo" aberto.
 *
 * Quem escreve são os eventos do Rust (`UpdateNotice`) e os botões. O aviso e a tela Aplicativo
 * leem daqui, então os dois mostram a mesma versão pronta, e o Reiniciar de um ou de outro pede a
 * mesma confirmação durante uma chamada, no próprio aviso.
 */
import { create } from "zustand";
import { persist } from "zustand/middleware";
import {
	installUpdate,
	isAppError,
	type WhatsNew,
	whatsNew,
} from "@/lib/tauri/commands";

/** O aviso no canto, nos estados do quadro "Atualização: avisos". */
export type UpdateNoticeState =
	| { kind: "ready" }
	| { kind: "confirm" }
	| { kind: "restarting" }
	| { kind: "failed"; message: string };

interface UpdaterState {
	/** A versão baixada que espera o Reiniciar (quem guarda é o Rust; aqui é o espelho). */
	readyVersion: string | null;
	/** O aviso no canto. `null` quando não há nada, ou depois do "Depois". */
	notice: UpdateNoticeState | null;
	/**
	 * A seção do CHANGELOG.md do "O que há de novo". Continua aqui depois de fechar, para o
	 * diálogo ter o que mostrar na animação de saída.
	 */
	whatsNew: WhatsNew | null;
	whatsNewOpen: boolean;
	/**
	 * A última versão cujo "O que há de novo" a pessoa já viu. Fica no `localStorage`, que é da pasta
	 * de dados do app (o identificador): o app instalado e o de desenvolvimento não se misturam.
	 */
	lastSeenVersion: string | null;
}

/** A chave de antes do `persist` (v0.2.20): lida uma vez, para quem já viu não ver de novo. */
const LEGACY_LAST_SEEN_KEY = "ashtar.lastSeenVersion";

export const useUpdaterStore = create<UpdaterState>()(
	persist(
		(): UpdaterState => ({
			readyVersion: null,
			notice: null,
			whatsNew: null,
			whatsNewOpen: false,
			lastSeenVersion: null,
		}),
		{
			name: "ashtar-updater",
			version: 1,
			// Só a versão vista vai para o disco; o aviso e a versão baixada são desta execução.
			partialize: (state) => ({ lastSeenVersion: state.lastSeenVersion }),
			merge: (persisted, current) => {
				const saved = (persisted as { lastSeenVersion?: unknown } | undefined)
					?.lastSeenVersion;
				const lastSeenVersion =
					typeof saved === "string"
						? saved
						: localStorage.getItem(LEGACY_LAST_SEEN_KEY);
				return { ...current, lastSeenVersion };
			},
		},
	),
);

/**
 * Quando o Reiniciar falha, a versão continua baixada: o Rust tenta de novo ao fechar o app. No
 * Linux não há nova tentativa sozinha, e o erro já vem com o que a pessoa pode fazer.
 */
const INSTALL_FAILED = "Tentamos de novo mais tarde.";

/** O Rust terminou de baixar uma versão (o evento `update-ready`, ou o `pendingUpdate` ao abrir). */
export function updateReady(version: string) {
	useUpdaterStore.setState((state) => ({
		readyVersion: version,
		// O "Reiniciando…" fica até o app fechar.
		notice:
			state.notice?.kind === "restarting" ? state.notice : { kind: "ready" },
	}));
}

/** A verificação falhou por assinatura, manifesto ou download (o evento `update-failed`). */
export function updateFailed(message: string) {
	useUpdaterStore.setState({ notice: { kind: "failed", message } });
}

/**
 * O Reiniciar do aviso e da tela Aplicativo. Numa chamada, primeiro pergunta no próprio aviso
 * ("Reiniciar agora?"); fora dela, instala na hora.
 */
export function restartToUpdate(inCall: boolean) {
	if (inCall) {
		useUpdaterStore.setState({ notice: { kind: "confirm" } });
		return;
	}
	void install();
}

/** O Reiniciar da confirmação. */
export function confirmRestart() {
	void install();
}

/**
 * O "Depois" da confirmação e o X do "Não deu para atualizar": o aviso some. A versão pronta, se
 * houver, continua baixada e é instalada ao fechar o app, e a tela Aplicativo ainda mostra o
 * Reiniciar.
 */
export function hideUpdateNotice() {
	useUpdaterStore.setState({ notice: null });
}

async function install() {
	useUpdaterStore.setState({ notice: { kind: "restarting" } });
	try {
		// Se der certo, não volta: o app fecha e o instalador abre.
		await installUpdate();
	} catch (error) {
		const message =
			isAppError(error) && error.kind === "UpdateInstall"
				? error.message
				: INSTALL_FAILED;
		useUpdaterStore.setState({ notice: { kind: "failed", message } });
	}
}

/**
 * Na abertura: mostra o "O que há de novo" uma vez, na primeira abertura depois de atualizar, com
 * todas as versões desde a última vista (quem pulou alguma vê o que mudou nelas também, v0.4). Sem
 * seção no CHANGELOG.md, não mostra nada.
 */
export async function showWhatsNewOnce() {
	const { lastSeenVersion } = useUpdaterStore.getState();
	const content = await whatsNew(lastSeenVersion).catch(() => null);
	if (!content || lastSeenVersion === content.version) return;
	useUpdaterStore.setState({ whatsNew: content, whatsNewOpen: true });
}

/** O link "Ver o que há de novo nesta versão" da tela Aplicativo: abre mesmo que já tenha sido visto. */
export async function openWhatsNew() {
	const content = await whatsNew(null).catch(() => null);
	if (content)
		useUpdaterStore.setState({ whatsNew: content, whatsNewOpen: true });
}

/** Entendi, Esc ou clicar fora: fecha e guarda a versão como vista. */
export function closeWhatsNew() {
	const content = useUpdaterStore.getState().whatsNew;
	useUpdaterStore.setState({
		whatsNewOpen: false,
		...(content && { lastSeenVersion: content.version }),
	});
}
