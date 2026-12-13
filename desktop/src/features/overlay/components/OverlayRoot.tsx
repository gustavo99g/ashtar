/**
 * A página do overlay (`overlay.html`, ADR 0039): ocupa o monitor do jogo inteiro e desenha os
 * cartões nos cantos. Não tem router, sessão nem tempo real: o resumo vem da janela principal
 * (`overlay:state`), o alvo e as notificações vêm do Rust, e cada botão vira um pedido
 * (`overlay:action`). O visual segue os quadros "Overlay — …" do canvas: vidro escuro translúcido
 * por cima do jogo, texto com sombra.
 *
 * - **Passivo** (quadro "Overlay — no jogo"): o cartão da sala no canto escolhido (ou onde foi
 *   fixado), com o selo TRANSMITINDO e o "Você está mudo" embaixo dele; "só quem fala" vira
 *   pílulas; no Pressionar para falar, a sua tecla e o anel dourado. O aviso do atalho de mudo
 *   no alto (2 s), a dica do atalho embaixo ao entrar no jogo (5 s) e as notificações embaixo à
 *   direita. O mouse passa.
 * - **Aberto** (pelo atalho): o jogo escurece, a barra de cima diz por cima de quê, e os painéis
 *   da sala (ou das salas, fora da voz) e da transmissão aparecem com os botões. O alfinete fixa
 *   o painel no modo passivo; arrastar pelo título muda o lugar.
 *
 * Desempenho (decisão 20): sem animação contínua além da bolinha do selo (parada com "reduzir
 * movimento"); o anel de quem fala muda por classe. Sem nada a mostrar, a página avisa o Rust
 * (`overlay_content`) e a janela esconde.
 */
import {
	HeadphoneOffIcon,
	HeadphonesIcon,
	MicIcon,
	MicOffIcon,
	MonitorIcon,
	PauseIcon,
	PhoneOffIcon,
	PinIcon,
	PlayIcon,
	ScreenShareIcon,
	Volume2Icon,
} from "lucide-react";
import {
	type CSSProperties,
	type PointerEvent as ReactPointerEvent,
	type ReactNode,
	useCallback,
	useEffect,
	useRef,
	useState,
} from "react";
import logo from "@/assets/ashtar.svg";
import { Avatar } from "@/features/identity";
import {
	type Card,
	parseCard,
	playSound,
	pushCard,
} from "@/features/notifications/window";
import {
	DEFAULT_OVERLAY_PREFS,
	NO_OVERLAY,
	notificationOpen,
	onOverlayNotification,
	onOverlaySettings,
	onOverlayState,
	onOverlayView,
	type OverlayCardPlace,
	overlayClose,
	overlayContent,
	type OverlayPrefs,
	overlaySettings,
	type OverlayView,
	overlayView,
	sendOverlayAction,
	setOverlaySettings,
} from "@/lib/tauri/commands";
import { cn } from "@/lib/utils";
import {
	airTime,
	EMPTY_STATE,
	type OverlayAction,
	type OverlayAudio,
	type OverlayMember,
	type OverlayRoom,
	type OverlayShareChoice,
	type OverlayState,
	parseOverlayState,
	showsCard,
	visibleMembers,
} from "../model/state";

/** Quanto uma notificação fica no overlay. */
export const OVERLAY_CARD_MS = 6000;
/** Quanto o aviso do atalho de mudo fica no alto. */
export const TOAST_MS = 2000;
/** Quanto a dica "Ashtar ativo" fica ao entrar num jogo. */
export const HINT_MS = 5000;

/** Onde cada painel fica no modo aberto, se nunca foi arrastado (fração do monitor). */
const OPEN_DEFAULTS: Record<"voice" | "share", OverlayCardPlace> = {
	voice: { pinned: false, x: 0.25, y: 0.22 },
	share: { pinned: false, x: 0.5, y: 0.22 },
};

/* As cores dos quadros do overlay (o vidro, o texto claro e o apagado). */
const SHADOW = "[text-shadow:0_1px_2px_rgb(0_0_0/60%)]";
const GLASS_BORDER =
	"border border-white/14 shadow-[0_6px_20px_rgb(0_0_0/25%)]";
const DIM_TEXT = "text-[#a3b8de]";
const SOFT_TEXT = "text-[#d3def2]";
const CAPS = "text-[11px] font-bold tracking-[0.06em] uppercase";

function act(action: OverlayAction): void {
	void sendOverlayAction(action).catch(() => {});
}

/** Um valor que some sozinho depois de `ms`. */
function useTimed<T>(ms: number): [T | null, (value: T) => void] {
	const [value, setValue] = useState<T | null>(null);
	const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
	useEffect(() => () => clearTimeout(timer.current), []);
	const show = useCallback(
		(next: T) => {
			setValue(next);
			clearTimeout(timer.current);
			timer.current = setTimeout(() => setValue(null), ms);
		},
		[ms],
	);
	return [value, show];
}

/** O aviso do atalho de mudo (quadro "Overlay — atalho de mudo"). */
interface Toast {
	text: string;
	off: boolean;
	kind: "mic" | "audio";
}

export function OverlayRoot() {
	const [view, setView] = useState<OverlayView>(NO_OVERLAY);
	const [state, setState] = useState<OverlayState>(EMPTY_STATE);
	const [prefs, setPrefs] = useState<OverlayPrefs>(DEFAULT_OVERLAY_PREFS);
	const [cards, setCards] = useState<Card[]>([]);
	const [toast, showToast] = useTimed<Toast>(TOAST_MS);
	const [hint, showHint] = useTimed<true>(HINT_MS);
	const version = useRef(0);
	const now = useNow(state.share.status === "active" && view.active);

	useEffect(() => {
		void overlayView()
			.then(setView)
			.catch(() => {});
		void overlaySettings()
			.then(setPrefs)
			.catch(() => {});
		const stops = [
			onOverlayView(setView),
			onOverlaySettings(setPrefs),
			onOverlayState((value) => {
				const parsed = parseOverlayState(value);
				if (parsed) setState(parsed);
			}),
		];
		return () => {
			for (const stop of stops) void stop.then((unlisten) => unlisten());
		};
	}, []);

	// As notificações: o filtro das configurações, a pilha de três e o tempo de cada uma.
	const prefsRef = useRef(prefs);
	prefsRef.current = prefs;
	useEffect(() => {
		const stop = onOverlayNotification((value) => {
			const card = parseCard(value);
			if (!card || !showsCard(card, prefsRef.current)) return;
			version.current += 1;
			const at = version.current;
			setCards((current) => pushCard(current, card, at));
			if (card.sound) playSound(card.sound);
			setTimeout(
				() =>
					setCards((current) =>
						current.filter(
							(known) => known.key !== card.key || known.version !== at,
						),
					),
				OVERLAY_CARD_MS,
			);
		});
		return () => void stop.then((unlisten) => unlisten());
	}, []);

	// O aviso do atalho de mudo e de surdo: quando o estado muda com o overlay à vista.
	const muted = state.voice?.muted ?? null;
	const deafened = state.voice?.deafened ?? null;
	const before = useRef({ muted, deafened });
	useEffect(() => {
		const old = before.current;
		before.current = { muted, deafened };
		if (!view.active || old.muted === null || muted === null) return;
		if (deafened !== old.deafened)
			showToast({
				kind: "audio",
				off: deafened === true,
				text: deafened ? "Áudio desligado" : "Áudio ligado",
			});
		else if (muted !== old.muted)
			showToast({
				kind: "mic",
				off: muted,
				text: muted ? "Microfone desligado" : "Microfone ligado",
			});
	}, [muted, deafened, view.active, showToast]);

	// A dica do atalho, na primeira vez de cada jogo na sessão.
	useEffect(() => {
		if (view.active && view.first && view.name) showHint(true);
	}, [view.active, view.first, view.name, showHint]);

	const voice = state.voice;
	const share = state.share;
	const sharing = share.status === "active";
	const content =
		view.active &&
		(voice !== null ||
			sharing ||
			cards.length > 0 ||
			toast !== null ||
			hint !== null);
	useEffect(() => {
		void overlayContent(content).catch(() => {});
	}, [content]);

	if (!view.active) return null;

	const savePlace = (card: "voice" | "share", place: OverlayCardPlace) => {
		const next = { ...prefs, cards: { ...prefs.cards, [card]: place } };
		setPrefs(next);
		void setOverlaySettings(next).catch(() => {});
	};

	const glass: CSSProperties = {
		backgroundColor: `rgb(7 11 22 / ${prefs.opacity}%)`,
	};
	const voicePlace = prefs.cards.voice ?? OPEN_DEFAULTS.voice;
	const sharePlace = prefs.cards.share ?? OPEN_DEFAULTS.share;
	const anyPinned = voicePlace.pinned || (voice !== null && sharePlace.pinned);
	const passiveStack = !view.open && (
		<PassiveStack state={state} prefs={prefs} now={now} glass={glass} />
	);
	const bottomRight = prefs.corner === "bottomRight" && !voicePlace.pinned;

	return (
		<div className="fixed inset-0 overflow-hidden font-sans text-[#e2e8f0] select-none">
			{view.open && (
				<>
					<button
						type="button"
						aria-label="Voltar ao jogo"
						className="absolute inset-0 cursor-default bg-[rgb(4_6_13/62%)]"
						onClick={() => void overlayClose().catch(() => {})}
					/>
					<TopBar view={view} shortcut={state.shortcut} />
				</>
			)}

			{toast && (
				<MuteToast
					toast={toast}
					shortcut={toast.kind === "mic" ? state.muteShortcut : null}
				/>
			)}
			{hint && !view.open && (
				<div
					role="status"
					style={glass}
					className={cn(
						"absolute bottom-[90px] left-1/2 flex -translate-x-1/2 items-center gap-2 rounded-full px-3.5 py-2 text-[13px]",
						GLASS_BORDER,
						SOFT_TEXT,
					)}
				>
					<img src={logo} alt="" className="size-[18px] rounded-[5px]" />
					{state.shortcut ? (
						<>
							<span>Ashtar ativo · aperte</span>
							<Kbd label={state.shortcut} />
							<span>para abrir</span>
						</>
					) : (
						<span>
							Ashtar ativo · o atalho do overlay fica em Configurações › Overlay
						</span>
					)}
				</div>
			)}

			{view.open ? (
				<>
					<Movable
						card="voice"
						width={voice ? 320 : 360}
						place={voicePlace}
						onPlace={(place) => savePlace("voice", place)}
						title={voice ? voice.title : "Salas de voz"}
						icon={<Volume2Icon aria-hidden="true" className="size-4" />}
						note={anyPinned}
					>
						{voice ? (
							<VoiceControls state={state} />
						) : (
							<RoomList state={state} />
						)}
					</Movable>
					{voice && (
						<Movable
							card="share"
							width={360}
							place={sharePlace}
							onPlace={(place) => savePlace("share", place)}
							title={sharing ? "Sua transmissão" : "Transmitir"}
							icon={<ScreenShareIcon aria-hidden="true" className="size-4" />}
						>
							{sharing ? (
								<ShareControls state={state} now={now} />
							) : (
								<ShareStart state={state} view={view} />
							)}
						</Movable>
					)}
				</>
			) : (
				<>
					{voicePlace.pinned ? (
						<div
							className="absolute"
							style={{
								left: `${voicePlace.x * 100}%`,
								top: `${voicePlace.y * 100}%`,
							}}
						>
							{passiveStack}
						</div>
					) : (
						!bottomRight && (
							<div className={cn("absolute flex", CORNER_CLASS[prefs.corner])}>
								{passiveStack}
							</div>
						)
					)}
					{sharing && voice && sharePlace.pinned && (
						<div
							className="absolute"
							style={{
								left: `${sharePlace.x * 100}%`,
								top: `${sharePlace.y * 100}%`,
							}}
						>
							<LivePill state={state} now={now} glass={glass} />
						</div>
					)}
				</>
			)}

			{(cards.length > 0 || (bottomRight && passiveStack)) && (
				<div className="absolute right-6 bottom-6 flex w-[320px] flex-col items-end gap-2.5">
					{cards.length > 0 && (
						<div
							role="region"
							aria-label="Notificações"
							className="flex w-full flex-col gap-2.5"
						>
							{[...cards].reverse().map((card, index, all) => (
								<NotificationCard
									key={card.key}
									card={card}
									showText={prefs.showText}
									open={view.open}
									old={index < all.length - 1}
									glass={glass}
								/>
							))}
						</div>
					)}
					{bottomRight && passiveStack}
				</div>
			)}
		</div>
	);
}

/** A hora de agora, de segundo em segundo, só enquanto `running` (o tempo no ar). */
function useNow(running: boolean): number {
	const [now, setNow] = useState(() => Date.now());
	useEffect(() => {
		if (!running) return;
		setNow(Date.now());
		const timer = setInterval(() => setNow(Date.now()), 1000);
		return () => clearInterval(timer);
	}, [running]);
	return now;
}

const CORNER_CLASS: Record<OverlayPrefs["corner"], string> = {
	topLeft: "top-5 left-5",
	topRight: "top-5 right-5",
	bottomLeft: "bottom-5 left-5",
	bottomRight: "bottom-6 right-6",
};

/** O nome do atalho como uma tecla só, como nos quadros: "Alt + `". */
function Kbd({ label, small = false }: { label: string; small?: boolean }) {
	return (
		<kbd
			className={cn(
				"font-mono text-white",
				small
					? "rounded-[4px] border border-white/18 bg-[rgb(34_48_78/80%)] px-1.5 py-px text-[11px]"
					: "rounded-[5px] border border-[#3b4f7a] bg-[#22304e] px-[7px] py-0.5 text-xs",
			)}
		>
			{label.replace(/\+(?!$)/g, " + ")}
		</kbd>
	);
}

/** A barra de cima do modo aberto: por cima de quê, e como voltar ao jogo. */
function TopBar({
	view,
	shortcut,
}: {
	view: OverlayView;
	shortcut: string | null;
}) {
	return (
		<div className="absolute inset-x-0 top-0 flex h-16 items-center gap-3 border-b border-[rgb(163_184_222/15%)] bg-[rgb(4_6_13/35%)] px-[100px]">
			<img src={logo} alt="" className="size-6 rounded-[5px]" />
			<span className="text-[15px] font-bold text-white">Ashtar</span>
			{view.name && (
				<span className={cn("text-[13px]", DIM_TEXT)}>
					por cima de {view.name}
				</span>
			)}
			<span
				className={cn("ml-auto flex items-center gap-2 text-[13px]", SOFT_TEXT)}
			>
				{shortcut && (
					<>
						<Kbd label={shortcut} />
						ou
					</>
				)}
				<Kbd label="Esc" />
				para voltar ao jogo
			</span>
		</div>
	);
}

/** O aviso no alto quando o mudo muda pelo atalho. */
function MuteToast({
	toast,
	shortcut,
}: {
	toast: Toast;
	shortcut: string | null;
}) {
	const Icon =
		toast.kind === "audio"
			? toast.off
				? HeadphoneOffIcon
				: HeadphonesIcon
			: toast.off
				? MicOffIcon
				: MicIcon;
	return (
		<div
			role="status"
			className={cn(
				"absolute top-16 left-1/2 flex -translate-x-1/2 items-center gap-2.5 rounded-full bg-[rgb(7_11_22/42%)] py-2 pr-3.5 pl-2",
				GLASS_BORDER,
			)}
		>
			<span
				className={cn(
					"flex size-7 items-center justify-center rounded-full",
					toast.off
						? "bg-[rgb(248_113_113/18%)] text-[#fca5a5]"
						: "bg-[rgb(34_197_94/18%)] text-[#86efac]",
				)}
			>
				<Icon aria-hidden="true" className="size-4" />
			</span>
			<span className={cn("text-sm font-semibold text-white", SHADOW)}>
				{toast.text}
			</span>
			{shortcut && <Kbd label={shortcut} small />}
		</div>
	);
}

/** O passivo: o cartão da sala (ou as pílulas de quem fala), o selo e o aviso de mudo. */
function PassiveStack({
	state,
	prefs,
	now,
	glass,
}: {
	state: OverlayState;
	prefs: OverlayPrefs;
	now: number;
	glass: CSSProperties;
}) {
	const voice = state.voice;
	const sharing = state.share.status === "active";
	const warning = voice !== null && prefs.mutedWarning && voice.mutedWarning;
	if (!voice && !sharing) return null;
	return (
		<div data-slot="overlay-card" className="flex w-[220px] flex-col gap-2.5">
			{voice &&
				(prefs.onlySpeaking ? (
					<SpeakingPills
						members={visibleMembers(voice.members, true)}
						glass={glass}
					/>
				) : (
					<section
						aria-label="Sala de voz"
						style={glass}
						className={cn(
							"flex flex-col gap-2 rounded-xl px-3 py-2.5",
							GLASS_BORDER,
						)}
					>
						<span
							className={cn(
								"flex min-w-0 items-center gap-1.5",
								CAPS,
								DIM_TEXT,
							)}
						>
							<img
								src={logo}
								alt=""
								className="size-[18px] shrink-0 rounded-[5px]"
							/>
							<span className="truncate">{voice.title}</span>
						</span>
						<ul className="flex flex-col gap-2">
							{voice.members.map((member) => (
								<PassiveRow
									key={member.id}
									member={member}
									pushToTalk={member.isLocal ? voice.pushToTalk : null}
								/>
							))}
						</ul>
					</section>
				))}
			{sharing && <LivePill state={state} now={now} glass={glass} />}
			{warning && (
				<div
					role="alert"
					style={glass}
					className="flex items-center gap-2.5 rounded-xl border border-[rgb(248_113_113/30%)] px-3 py-2.5 shadow-[0_6px_20px_rgb(0_0_0/25%)]"
				>
					<span className="flex size-[30px] shrink-0 items-center justify-center rounded-full bg-[rgb(248_113_113/18%)] text-[#fca5a5]">
						<MicOffIcon aria-hidden="true" className="size-4" />
					</span>
					<span className="flex flex-col gap-px">
						<span className={cn("text-sm font-semibold text-white", SHADOW)}>
							Você está mudo
						</span>
						<span className={cn("text-xs", SOFT_TEXT, SHADOW)}>
							ninguém está te ouvindo
						</span>
					</span>
				</div>
			)}
		</div>
	);
}

/** O anel de quem fala (verde) ou da sua tecla apertada no Pressionar para falar (dourado). */
function Ring({
	member,
	size,
	gold = false,
}: {
	member: { nick: string; name: string; speaking?: boolean };
	size: number;
	gold?: boolean;
}) {
	return (
		<span
			data-speaking={member.speaking || undefined}
			className={cn(
				"shrink-0 rounded-full ring-2 ring-transparent",
				member.speaking && (gold ? "ring-gold" : "ring-[#22c55e]"),
			)}
		>
			<Avatar nick={member.nick} displayName={member.name} size={size} />
		</span>
	);
}

/** Os sinais de uma pessoa: sem áudio, mudo e o ícone de quem transmite. */
function Marks({ member }: { member: OverlayMember }) {
	return (
		<>
			{member.sharing && (
				<ScreenShareIcon
					aria-label="transmitindo a tela"
					className="size-3.5 shrink-0 text-link"
				/>
			)}
			{member.deafened ? (
				<HeadphoneOffIcon
					aria-label="Sem áudio"
					className="size-3.5 shrink-0 text-[#f87171]"
				/>
			) : (
				member.micOff && (
					<MicOffIcon
						aria-label="Mudo"
						className="size-3.5 shrink-0 text-[#f87171]"
					/>
				)
			)}
		</>
	);
}

function PassiveRow({
	member,
	pushToTalk,
}: {
	member: OverlayMember;
	pushToTalk: string | null;
}) {
	return (
		<li className="flex items-center gap-2">
			<Ring member={member} size={28} gold={pushToTalk !== null} />
			<span
				className={cn(
					"min-w-0 truncate text-[13px]",
					SHADOW,
					member.speaking
						? "font-semibold text-white"
						: cn("font-medium", SOFT_TEXT),
				)}
			>
				{member.name}
			</span>
			<Marks member={member} />
			{pushToTalk !== null && (
				<span className="ml-auto">
					{pushToTalk ? (
						<Kbd label={pushToTalk} small />
					) : (
						<span className="text-[11px] text-[#fcd34d]">sem atalho</span>
					)}
				</span>
			)}
		</li>
	);
}

/** "Só quem fala" (quadro "Overlay — só quem fala"): uma pílula por pessoa falando. */
function SpeakingPills({
	members,
	glass,
}: {
	members: OverlayMember[];
	glass: CSSProperties;
}) {
	if (members.length === 0) return null;
	return (
		<ul
			aria-label="Falando agora"
			className="flex flex-col items-start gap-1.5"
		>
			{members.map((member) => (
				<li
					key={member.id}
					style={glass}
					className={cn(
						"flex items-center gap-2 rounded-full py-[5px] pr-3 pl-[5px]",
						GLASS_BORDER,
					)}
				>
					<Ring member={member} size={28} />
					<span className={cn("text-[13px] font-semibold text-white", SHADOW)}>
						{member.name}
					</span>
					<Marks member={member} />
				</li>
			))}
		</ul>
	);
}

/** O selo TRANSMITINDO (ou PAUSADA) com a bolinha. */
function LiveBadge({ paused }: { paused: boolean }) {
	return (
		<span className="inline-flex items-center rounded-[4px] bg-gold px-1.5 py-0.5 text-[10px] font-bold tracking-[0.05em] text-[#070b16]">
			{!paused && (
				<span
					aria-hidden="true"
					className="mr-1 inline-block size-[5px] animate-pulse rounded-full bg-current motion-reduce:animate-none"
				/>
			)}
			{paused ? "PAUSADA" : "TRANSMITINDO"}
		</span>
	);
}

function viewersLabel(viewers: number): string {
	return viewers === 1 ? "1 assistindo" : `${viewers} assistindo`;
}

/** A pílula da transmissão no passivo: o selo, o tempo no ar e quantos assistem. */
function LivePill({
	state,
	now,
	glass,
}: {
	state: OverlayState;
	now: number;
	glass: CSSProperties;
}) {
	const share = state.share;
	if (share.status !== "active") return null;
	return (
		<div
			style={glass}
			className={cn(
				"flex w-max items-center gap-2 rounded-lg px-2.5 py-1.5 text-xs",
				GLASS_BORDER,
			)}
		>
			<LiveBadge paused={share.paused} />
			{share.startedAt !== null && (
				<span className="font-mono">{airTime(share.startedAt, now)}</span>
			)}
			<span className={DIM_TEXT}>· {viewersLabel(share.viewers)}</span>
		</div>
	);
}

/** Um painel do modo aberto: arrasta pelo título e fixa pelo alfinete. */
function Movable({
	card,
	width,
	place,
	onPlace,
	title,
	icon,
	note = false,
	children,
}: {
	card: "voice" | "share";
	width: number;
	place: OverlayCardPlace;
	onPlace: (place: OverlayCardPlace) => void;
	title: string;
	icon: ReactNode;
	/** O aviso do fixado embaixo deste painel. */
	note?: boolean;
	children: ReactNode;
}) {
	const [drag, setDrag] = useState<{ x: number; y: number } | null>(null);
	const start = useRef<{ px: number; py: number; x: number; y: number } | null>(
		null,
	);
	const at = drag ?? place;

	const down = (event: ReactPointerEvent<HTMLElement>) => {
		if (event.button !== 0) return;
		if ((event.target as HTMLElement).closest("button")) return;
		event.currentTarget.setPointerCapture(event.pointerId);
		start.current = { px: event.clientX, py: event.clientY, x: at.x, y: at.y };
	};
	const move = (event: ReactPointerEvent<HTMLElement>) => {
		const from = start.current;
		if (!from) return;
		const clamp = (value: number) => Math.min(0.95, Math.max(0, value));
		setDrag({
			x: clamp(from.x + (event.clientX - from.px) / window.innerWidth),
			y: clamp(from.y + (event.clientY - from.py) / window.innerHeight),
		});
	};
	const up = () => {
		start.current = null;
		if (drag) onPlace({ ...place, x: drag.x, y: drag.y });
		setDrag(null);
	};

	return (
		<section
			aria-label={title}
			data-slot="overlay-card"
			data-card={card}
			className="absolute flex flex-col overflow-visible rounded-[14px] border border-white/14 bg-[rgb(12_18_32/55%)] shadow-[0_12px_32px_rgb(0_0_0/30%)]"
			style={{ left: `${at.x * 100}%`, top: `${at.y * 100}%`, width }}
		>
			<header
				className="flex h-11 shrink-0 cursor-grab items-center gap-2 border-b border-white/10 pr-2 pl-3.5 active:cursor-grabbing"
				onPointerDown={down}
				onPointerMove={move}
				onPointerUp={up}
			>
				<span className={cn("flex", DIM_TEXT)}>{icon}</span>
				<span className="min-w-0 flex-1 truncate text-sm font-bold">
					{title}
				</span>
				<button
					type="button"
					aria-pressed={place.pinned}
					aria-label={place.pinned ? "Desafixar do jogo" : "Fixar no jogo"}
					title={place.pinned ? "Desafixar do jogo" : "Fixar no jogo"}
					onClick={() => onPlace({ ...place, pinned: !place.pinned })}
					className={cn(
						"flex size-7 items-center justify-center rounded-md",
						place.pinned
							? "bg-[#3d300a] text-gold"
							: cn(DIM_TEXT, "hover:bg-[#1b2741] hover:text-[#e2e8f0]"),
					)}
				>
					<PinIcon aria-hidden="true" className="size-[15px]" />
				</button>
			</header>
			{children}
			{note && (
				<p
					className={cn(
						"absolute top-full left-0 mt-6 flex w-max items-center gap-2 text-[13px]",
						SOFT_TEXT,
					)}
				>
					<span className="flex size-6 items-center justify-center rounded-md bg-[#3d300a] text-gold">
						<PinIcon aria-hidden="true" className="size-[15px]" />
					</span>
					Fixado: continua no jogo depois que o overlay fecha. Arraste pelo
					título para mudar de lugar.
				</p>
			)}
		</section>
	);
}

function PanelButton({
	label,
	tone = "default",
	disabled = false,
	onClick,
	children,
}: {
	label: string;
	tone?: "default" | "off" | "danger";
	disabled?: boolean;
	onClick: () => void;
	children: ReactNode;
}) {
	return (
		<button
			type="button"
			aria-label={label}
			title={label}
			aria-pressed={tone === "off"}
			disabled={disabled}
			onClick={onClick}
			className={cn(
				"flex h-10 flex-1 items-center justify-center rounded-[10px] disabled:opacity-50",
				tone === "danger"
					? "bg-[#dc2626] text-white hover:brightness-110"
					: tone === "off"
						? "bg-[rgb(248_113_113/18%)] text-[#fca5a5]"
						: "bg-[rgb(34_48_78/70%)] hover:bg-[#1b2741]",
			)}
		>
			{children}
		</button>
	);
}

function VoiceControls({ state }: { state: OverlayState }) {
	const voice = state.voice;
	if (!voice) return null;
	return (
		<>
			<ul className="flex max-h-80 flex-col overflow-y-auto px-3.5 py-1.5">
				{voice.members.map((member) => (
					<li key={member.id} className="flex items-center gap-2.5 py-[7px]">
						<Ring member={member} size={32} />
						<span className="flex min-w-0 flex-1 items-center gap-1.5 text-sm">
							<span className="truncate">{member.name}</span>
							<Marks member={member} />
						</span>
						{member.isLocal ? (
							<span className={cn("text-xs", DIM_TEXT)}>você</span>
						) : (
							member.speaking && (
								<span className="text-xs font-semibold text-[#4ade80]">
									falando
								</span>
							)
						)}
					</li>
				))}
				{voice.members.length === 0 && (
					<li className={cn("py-[7px] text-xs", DIM_TEXT)}>
						{voice.connected ? "Só você por aqui." : "Conectando…"}
					</li>
				)}
			</ul>
			<div className="flex gap-2 border-t border-white/10 px-3.5 py-3">
				<PanelButton
					label={voice.muted ? "Ativar microfone" : "Desativar microfone"}
					tone={voice.muted ? "off" : "default"}
					disabled={voice.serverMuted}
					onClick={() => act({ kind: "mute", muted: !voice.muted })}
				>
					{voice.muted ? (
						<MicOffIcon aria-hidden="true" className="size-[18px]" />
					) : (
						<MicIcon aria-hidden="true" className="size-[18px]" />
					)}
				</PanelButton>
				<PanelButton
					label={voice.deafened ? "Ativar áudio" : "Desativar áudio"}
					tone={voice.deafened ? "off" : "default"}
					onClick={() => act({ kind: "deafen", deafened: !voice.deafened })}
				>
					{voice.deafened ? (
						<HeadphoneOffIcon aria-hidden="true" className="size-[18px]" />
					) : (
						<HeadphonesIcon aria-hidden="true" className="size-[18px]" />
					)}
				</PanelButton>
				<PanelButton
					label={voice.kind === "call" ? "Desligar a ligação" : "Sair da sala"}
					tone="danger"
					onClick={() => act({ kind: "leave" })}
				>
					<PhoneOffIcon aria-hidden="true" className="size-[18px]" />
				</PanelButton>
			</div>
		</>
	);
}

/** Fora da voz (quadro "Overlay — entrar numa sala"): as salas, quem está em cada uma, Entrar. */
function RoomList({ state }: { state: OverlayState }) {
	const busiest = state.rooms.reduce<OverlayRoom | null>(
		(best, room) =>
			room.people.length > (best?.people.length ?? 0) ? room : best,
		null,
	);
	return (
		<>
			<ul className="flex max-h-96 flex-col overflow-y-auto">
				{state.rooms.map((room) => (
					<li
						key={room.id}
						className="flex items-center gap-3 border-b border-white/8 px-3.5 py-2.5"
					>
						<Volume2Icon
							aria-hidden="true"
							className={cn("size-4", DIM_TEXT)}
						/>
						<span className="flex min-w-0 flex-1 flex-col gap-1">
							<span className="truncate text-sm font-semibold text-white">
								{room.name}
							</span>
							<span className="flex items-center gap-2">
								{room.people.length > 0 && (
									<span className="flex -space-x-1.5">
										{room.people.slice(0, 5).map((person) => (
											<span
												key={person.id}
												className="rounded-full ring-2 ring-[#0c1220]"
											>
												<Avatar
													nick={person.nick}
													displayName={person.name}
													size={20}
												/>
											</span>
										))}
									</span>
								)}
								<span className={cn("text-xs", DIM_TEXT)}>
									{room.people.length === 0
										? "vazia"
										: `${room.people.length} na sala`}
								</span>
							</span>
						</span>
						<button
							type="button"
							onClick={() => act({ kind: "join", channelId: room.id })}
							className={cn(
								"h-8 rounded-lg px-3.5 text-[13px] font-semibold",
								room === busiest
									? "bg-primary text-white hover:brightness-110"
									: "bg-[rgb(34_48_78/70%)] hover:bg-[#1b2741]",
							)}
						>
							Entrar
						</button>
					</li>
				))}
			</ul>
			<p className={cn("px-3.5 py-3 text-xs", DIM_TEXT)}>
				{state.rooms.length === 0
					? "Nenhuma sala de voz no grupo."
					: "Você não está em nenhuma sala. Entrar não tira você do jogo."}
			</p>
		</>
	);
}

const AUDIO_OPTIONS: { id: OverlayAudio; label: string }[] = [
	{ id: "off", label: "Sem áudio" },
	{ id: "application", label: "Aplicativo" },
	{ id: "system", label: "Sistema" },
];

/** O grupo segmentado dos painéis (Qualidade, Áudio). */
function Segmented<T extends string>({
	label,
	options,
	value,
	onChange,
	hint,
}: {
	label: string;
	options: { id: T; label: string; title?: string }[];
	value: T | null;
	onChange: (value: T) => void;
	hint?: string;
}) {
	return (
		<section className="flex flex-col gap-1.5">
			<span className={cn(CAPS, DIM_TEXT)}>{label}</span>
			<div
				role="radiogroup"
				aria-label={label}
				className="flex gap-0.5 rounded-lg border border-white/12 bg-[rgb(4_6_13/45%)] p-[3px]"
			>
				{options.map((option) => (
					<button
						key={option.id}
						type="button"
						role="radio"
						aria-checked={value === option.id}
						title={option.title}
						onClick={() => onChange(option.id)}
						className={cn(
							"h-[30px] flex-1 rounded-md text-xs",
							value === option.id
								? "bg-primary font-semibold text-white"
								: cn("font-medium hover:text-[#e2e8f0]", DIM_TEXT),
						)}
					>
						{option.label}
					</button>
				))}
			</div>
			{hint && <span className={cn("text-xs", DIM_TEXT)}>{hint}</span>}
		</section>
	);
}

/** Antes de transmitir (quadro "Overlay — aberto, sem transmissão"). */
function ShareStart({
	state,
	view,
}: {
	state: OverlayState;
	view: OverlayView;
}) {
	const share = state.share;
	const [choice, setChoice] = useState<OverlayShareChoice>(() => ({
		...state.next,
		quality: state.next.quality || (state.qualities[1]?.id ?? ""),
	}));
	const quality = state.qualities.find((q) => q.id === choice.quality);
	const name = view.name ?? (view.game ? "o jogo" : "o aplicativo");
	return (
		<div className="flex flex-col gap-3 px-3.5 py-3">
			<div className="flex items-center gap-2.5">
				<span className="flex h-[63px] w-28 shrink-0 items-center justify-center rounded-lg border border-white/12 bg-[linear-gradient(170deg,#1e3a8a_0%,#172554_45%,#3b2a12_100%)]">
					<MonitorIcon aria-hidden="true" className="size-6 text-white/70" />
				</span>
				<span className="flex min-w-0 flex-1 flex-col gap-0.5">
					<span className={cn(CAPS, DIM_TEXT)}>Janela</span>
					<span className="truncate text-sm font-semibold text-white">
						{name}
					</span>
					<span className={cn("text-xs", DIM_TEXT)}>
						{view.game ? "o jogo aberto agora" : "o aplicativo aberto agora"}
					</span>
				</span>
			</div>
			<Segmented
				label="Qualidade"
				options={state.qualities.map((q) => ({
					id: q.id,
					label: q.label,
					title: q.spec,
				}))}
				value={choice.quality}
				onChange={(id) => setChoice({ ...choice, quality: id })}
				hint={quality?.description}
			/>
			<Segmented
				label="Áudio"
				options={AUDIO_OPTIONS}
				value={choice.audio}
				onChange={(id) => setChoice({ ...choice, audio: id })}
			/>
			<label className="flex items-center gap-2.5 text-[13px]">
				<button
					type="button"
					role="switch"
					aria-checked={choice.cursor}
					onClick={() => setChoice({ ...choice, cursor: !choice.cursor })}
					className={cn(
						"relative h-5 w-[34px] shrink-0 rounded-full",
						choice.cursor ? "bg-primary" : "bg-[#22304e]",
					)}
				>
					<span
						className={cn(
							"absolute top-0.5 size-4 rounded-full bg-white",
							choice.cursor ? "right-0.5" : "left-0.5",
						)}
					/>
				</button>
				Mostrar o cursor
			</label>
			<button
				type="button"
				disabled={share.status === "starting" || view.pid === null}
				onClick={() => {
					if (view.pid !== null)
						act({ kind: "share", pid: view.pid, game: view.game, choice });
				}}
				className="flex h-[42px] items-center justify-center gap-2 rounded-[10px] bg-gold text-sm font-bold text-[#070b16] hover:brightness-110 disabled:opacity-60"
			>
				<ScreenShareIcon aria-hidden="true" className="size-4" />
				{share.status === "starting" ? "Começando…" : `Transmitir ${name}`}
			</button>
		</div>
	);
}

/** Transmitindo (quadro "Overlay — aberto pelo atalho"). */
function ShareControls({ state, now }: { state: OverlayState; now: number }) {
	const share = state.share;
	if (share.status !== "active") return null;
	const quality = state.qualities.find((q) => q.id === share.quality);
	return (
		<div className="flex flex-col gap-3 px-3.5 py-3">
			<div className="relative flex h-28 items-center justify-center overflow-hidden rounded-lg border border-white/12 bg-[linear-gradient(170deg,#1e3a8a_0%,#172554_45%,#3b2a12_100%)] px-6">
				<span className="absolute top-2 left-2">
					<LiveBadge paused={share.paused} />
				</span>
				{share.startedAt !== null && (
					<span className="absolute top-2 right-2 rounded-[4px] bg-[rgb(4_6_13/75%)] px-1.5 py-0.5 font-mono text-[11px]">
						{airTime(share.startedAt, now)}
					</span>
				)}
				{share.title && (
					<span
						className={cn(
							"truncate text-[13px] font-semibold text-white",
							SHADOW,
						)}
					>
						{share.title}
					</span>
				)}
			</div>
			<div className={cn("flex items-center gap-2 text-xs", DIM_TEXT)}>
				<span
					className={cn(
						"size-2 rounded-full",
						share.paused ? "bg-gold" : "bg-[#22c55e]",
					)}
				/>
				{quality && (
					<span className={cn("font-mono", SOFT_TEXT)}>{quality.spec}</span>
				)}
				<span className="ml-auto">{viewersLabel(share.viewers)}</span>
			</div>
			<Segmented
				label="Qualidade"
				options={state.qualities.map((q) => ({
					id: q.id,
					label: q.label,
					title: q.spec,
				}))}
				value={share.quality}
				onChange={(id) => act({ kind: "quality", quality: id })}
			/>
			<Segmented
				label="Áudio"
				options={AUDIO_OPTIONS}
				value={share.audio}
				onChange={(id) => act({ kind: "audio", audio: id })}
			/>
			<div className="flex gap-2 pt-0.5">
				<button
					type="button"
					onClick={() => act({ kind: "pause", paused: !share.paused })}
					className="flex h-9 flex-1 items-center justify-center gap-1.5 rounded-lg bg-[#22304e] text-[13px] font-semibold hover:bg-[#1b2741]"
				>
					{share.paused ? (
						<PlayIcon aria-hidden="true" className="size-[15px]" />
					) : (
						<PauseIcon aria-hidden="true" className="size-[15px]" />
					)}
					{share.paused ? "Continuar" : "Pausar"}
				</button>
				<button
					type="button"
					onClick={() => act({ kind: "stop" })}
					className="h-9 flex-1 rounded-lg bg-[#dc2626] text-[13px] font-semibold text-white hover:brightness-110"
				>
					Parar
				</button>
			</div>
		</div>
	);
}

function NotificationCard({
	card,
	showText,
	open,
	old,
	glass,
}: {
	card: Card;
	showText: boolean;
	open: boolean;
	/** Uma mais antiga, em cima: apagada como no quadro. */
	old: boolean;
	glass: CSSProperties;
}) {
	const where = card.context.startsWith("#")
		? `em ${card.context}`
		: `· ${card.context}`;
	const body = (
		<>
			<Avatar
				nick={card.person.nick}
				displayName={card.person.displayName}
				size={32}
			/>
			<span className="flex min-w-0 flex-1 flex-col gap-0.5">
				<span
					className={cn(
						"flex min-w-0 items-baseline gap-1 text-xs",
						SOFT_TEXT,
						SHADOW,
					)}
				>
					<strong className="truncate font-semibold text-white">
						{card.title}
					</strong>
					<span className="truncate">{where}</span>
					{card.count > 1 && (
						<span className="ml-auto shrink-0 rounded-full bg-gold/15 px-1.5 text-[11px] font-semibold text-gold">
							{card.count} novas
						</span>
					)}
				</span>
				{showText && (
					<span className={cn("line-clamp-2 text-sm text-white", SHADOW)}>
						{card.body}
					</span>
				)}
			</span>
		</>
	);
	const className = cn(
		"flex w-full items-start gap-2.5 rounded-xl px-3 py-2.5 text-left",
		GLASS_BORDER,
		old && "opacity-60",
	);
	// No passivo o mouse passa pela janela: o cartão só é clicável com o overlay aberto.
	return open ? (
		<button
			type="button"
			data-slot="overlay-notification"
			style={glass}
			className={cn(className, "hover:opacity-100 hover:brightness-125")}
			onClick={() => void notificationOpen(card.target).catch(() => {})}
		>
			{body}
		</button>
	) : (
		<div data-slot="overlay-notification" style={glass} className={className}>
			{body}
		</div>
	);
}
