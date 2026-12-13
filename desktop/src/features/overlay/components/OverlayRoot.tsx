/**
 * A página do overlay (`overlay.html`, ADR 0039): ocupa o monitor do jogo inteiro e desenha os
 * cartões nos cantos. Não tem router, sessão nem tempo real: o resumo vem da janela principal
 * (`overlay:state`), o alvo e as notificações vêm do Rust, e cada botão vira um pedido
 * (`overlay:action`).
 *
 * - **Passivo** (quadro "Overlay — no jogo"): o cartão da sala no canto escolhido (ou onde foi
 *   fixado), o selo TRANSMITINDO, "Você está mudo", o aviso do atalho de mudo no alto (2 s), a
 *   dica do atalho ao entrar no jogo (5 s) e as notificações embaixo à direita. O mouse passa.
 * - **Aberto** (pelo atalho): o jogo escurece e os cartões da sala e da transmissão aparecem com
 *   os botões. O alfinete fixa o cartão no modo passivo; arrastar pelo título muda o lugar.
 *
 * Desempenho (decisão 20): sem animação contínua; o anel de quem fala muda por classe. Sem nada a
 * mostrar, a página avisa o Rust (`overlay_content`) e a janela esconde.
 */
import {
	HeadphoneOffIcon,
	HeadphonesIcon,
	LogOutIcon,
	MicIcon,
	MicOffIcon,
	MonitorUpIcon,
	PauseIcon,
	PinIcon,
	PinOffIcon,
	PlayIcon,
	SquareIcon,
	Volume2Icon,
	VolumeXIcon,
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
	type OverlayMember,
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

/** Onde cada cartão fica no modo aberto, se nunca foi arrastado (fração do monitor). */
const OPEN_DEFAULTS: Record<"voice" | "share", OverlayCardPlace> = {
	voice: { pinned: false, x: 0.3, y: 0.25 },
	share: { pinned: false, x: 0.52, y: 0.25 },
};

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

export function OverlayRoot() {
	const [view, setView] = useState<OverlayView>(NO_OVERLAY);
	const [state, setState] = useState<OverlayState>(EMPTY_STATE);
	const [prefs, setPrefs] = useState<OverlayPrefs>(DEFAULT_OVERLAY_PREFS);
	const [cards, setCards] = useState<Card[]>([]);
	const [toast, showToast] = useTimed<string>(TOAST_MS);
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
			showToast(deafened ? "Áudio desativado" : "Áudio ativado");
		else if (muted !== old.muted)
			showToast(muted ? "Microfone desativado" : "Microfone ativado");
	}, [muted, deafened, view.active, showToast]);

	// A dica do atalho, na primeira vez de cada jogo na sessão.
	useEffect(() => {
		if (view.active && view.first && view.name) showHint(true);
	}, [view.active, view.first, view.name, showHint]);

	const voice = state.voice;
	const share = state.share;
	const sharing = share.status === "active";
	const pinnedShare = prefs.cards.share?.pinned === true;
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

	const cardStyle: CSSProperties = view.open
		? {}
		: {
				backgroundColor: `color-mix(in oklab, var(--color-popover) ${prefs.opacity}%, transparent)`,
			};

	return (
		<div className="fixed inset-0 overflow-hidden text-foreground select-none">
			{view.open && (
				<button
					type="button"
					aria-label="Voltar ao jogo"
					className="absolute inset-0 cursor-default bg-black/55"
					onClick={() => void overlayClose().catch(() => {})}
				/>
			)}

			{toast && (
				<div
					role="status"
					className="absolute top-6 left-1/2 -translate-x-1/2 rounded-full border border-border-strong bg-popover px-4 py-1.5 text-[13px] font-semibold shadow-toast"
				>
					{toast}
				</div>
			)}
			{hint && !view.open && (
				<div
					role="status"
					className="absolute top-16 left-1/2 -translate-x-1/2 rounded-full border border-gold/40 bg-popover px-4 py-1.5 text-[13px] shadow-toast"
				>
					{state.shortcut
						? `Ashtar ativo · aperte ${state.shortcut} para abrir`
						: "Ashtar ativo · o atalho do overlay fica em Configurações › Overlay"}
				</div>
			)}

			{view.open ? (
				<>
					<Movable
						card="voice"
						place={prefs.cards.voice ?? OPEN_DEFAULTS.voice}
						onPlace={(place) => savePlace("voice", place)}
						title={voice ? voice.title : "Entrar numa sala"}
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
							place={prefs.cards.share ?? OPEN_DEFAULTS.share}
							onPlace={(place) => savePlace("share", place)}
							title={sharing ? "Sua transmissão" : "Transmitir"}
						>
							<ShareControls state={state} view={view} now={now} />
						</Movable>
					)}
					<span className="absolute bottom-6 left-1/2 -translate-x-1/2 text-xs text-white/80">
						Esc para voltar ao jogo
					</span>
				</>
			) : (
				<>
					{voice && (
						<Placed
							corner={prefs.corner}
							place={prefs.cards.voice}
							style={cardStyle}
						>
							<PassiveVoice state={state} prefs={prefs} now={now} />
						</Placed>
					)}
					{sharing && pinnedShare && prefs.cards.share && (
						<Placed corner={prefs.corner} place={prefs.cards.share} style={cardStyle}>
							<LiveBadge state={state} now={now} />
						</Placed>
					)}
				</>
			)}

			{cards.length > 0 && (
				<div
					role="region"
					aria-label="Notificações"
					className="absolute right-4 bottom-4 flex w-[340px] flex-col gap-2"
				>
					{cards.map((card) => (
						<NotificationCard
							key={card.key}
							card={card}
							showText={prefs.showText}
							open={view.open}
						/>
					))}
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
	topLeft: "top-4 left-4",
	topRight: "top-4 right-4",
	bottomLeft: "bottom-4 left-4",
};

/** Um cartão do modo passivo: onde foi fixado, ou no canto escolhido. */
function Placed({
	corner,
	place,
	style,
	children,
}: {
	corner: OverlayPrefs["corner"];
	place: OverlayCardPlace | undefined;
	style: CSSProperties;
	children: ReactNode;
}) {
	const pinned = place?.pinned === true;
	return (
		<div
			data-slot="overlay-card"
			className={cn(
				"absolute flex w-[260px] flex-col gap-1.5 rounded-xl border border-white/10 p-2.5 shadow-toast",
				!pinned && CORNER_CLASS[corner],
			)}
			style={
				pinned
					? { ...style, left: `${place.x * 100}%`, top: `${place.y * 100}%` }
					: style
			}
		>
			{children}
		</div>
	);
}

/** Um cartão do modo aberto: arrasta pelo título e fixa pelo alfinete. */
function Movable({
	card,
	place,
	onPlace,
	title,
	children,
}: {
	card: "voice" | "share";
	place: OverlayCardPlace;
	onPlace: (place: OverlayCardPlace) => void;
	title: string;
	children: ReactNode;
}) {
	const [drag, setDrag] = useState<{ x: number; y: number } | null>(null);
	const start = useRef<{ px: number; py: number; x: number; y: number } | null>(
		null,
	);
	const at = drag ?? place;

	const down = (event: ReactPointerEvent<HTMLDivElement>) => {
		if (event.button !== 0) return;
		event.currentTarget.setPointerCapture(event.pointerId);
		start.current = { px: event.clientX, py: event.clientY, x: at.x, y: at.y };
	};
	const move = (event: ReactPointerEvent<HTMLDivElement>) => {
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
			className="absolute flex w-[300px] flex-col gap-2.5 rounded-xl border border-border-strong bg-popover p-3 shadow-toast"
			style={{ left: `${at.x * 100}%`, top: `${at.y * 100}%` }}
		>
			<div className="flex items-center gap-2">
				<div
					role="presentation"
					className="min-w-0 flex-1 cursor-grab truncate text-sm font-bold active:cursor-grabbing"
					onPointerDown={down}
					onPointerMove={move}
					onPointerUp={up}
				>
					{title}
				</div>
				<button
					type="button"
					aria-pressed={place.pinned}
					aria-label={place.pinned ? "Soltar do jogo" : "Fixar no jogo"}
					title={place.pinned ? "Soltar do jogo" : "Fixar no jogo"}
					onClick={() => onPlace({ ...place, pinned: !place.pinned })}
					className={cn(
						"flex size-7 items-center justify-center rounded-md hover:bg-accent",
						place.pinned ? "text-gold" : "text-muted-foreground",
					)}
				>
					{place.pinned ? (
						<PinIcon aria-hidden="true" className="size-4" />
					) : (
						<PinOffIcon aria-hidden="true" className="size-4" />
					)}
				</button>
			</div>
			{children}
		</section>
	);
}

function MemberRow({ member }: { member: OverlayMember }) {
	return (
		<li className="flex items-center gap-2">
			<span
				data-speaking={member.speaking || undefined}
				className={cn(
					"rounded-full ring-2 ring-transparent",
					member.speaking && "ring-success",
				)}
			>
				<Avatar nick={member.nick} displayName={member.name} size={22} />
			</span>
			<span className="min-w-0 flex-1 truncate text-[13px] font-medium text-white [text-shadow:0_1px_2px_rgb(0_0_0/60%)]">
				{member.name}
			</span>
			{member.sharing && (
				<span className="rounded bg-gold px-1 text-[9px] font-bold text-black">
					AO VIVO
				</span>
			)}
			{member.deafened ? (
				<HeadphoneOffIcon
					aria-label="Sem áudio"
					className="size-3.5 text-destructive-text"
				/>
			) : (
				member.micOff && (
					<MicOffIcon aria-label="Mudo" className="size-3.5 text-destructive-text" />
				)
			)}
		</li>
	);
}

function PassiveVoice({
	state,
	prefs,
	now,
}: {
	state: OverlayState;
	prefs: OverlayPrefs;
	now: number;
}) {
	const voice = state.voice;
	if (!voice) return null;
	const members = visibleMembers(voice.members, prefs.onlySpeaking);
	return (
		<>
			<span className="truncate text-[11px] font-bold tracking-[0.06em] text-white/80 uppercase">
				{voice.title}
			</span>
			<ul className="flex flex-col gap-1.5">
				{members.map((member) => (
					<MemberRow key={member.id} member={member} />
				))}
			</ul>
			{prefs.mutedWarning && voice.mutedWarning && (
				<span
					role="status"
					className="flex items-center gap-1.5 rounded-md bg-destructive px-2 py-1 text-xs font-semibold text-destructive-foreground"
				>
					<MicOffIcon aria-hidden="true" className="size-3.5" />
					Você está mudo · ninguém está te ouvindo
				</span>
			)}
			{state.share.status === "active" && <LiveBadge state={state} now={now} />}
		</>
	);
}

function LiveBadge({ state, now }: { state: OverlayState; now: number }) {
	const share = state.share;
	if (share.status !== "active") return null;
	return (
		<span className="flex items-center gap-2 text-xs text-white">
			<span className="rounded bg-gold px-1.5 py-px text-[10px] font-bold text-black">
				{share.paused ? "PAUSADA" : "TRANSMITINDO"}
			</span>
			{share.startedAt !== null && <span>{airTime(share.startedAt, now)}</span>}
			<span className="text-white/80">
				{share.viewers === 1 ? "1 assistindo" : `${share.viewers} assistindo`}
			</span>
		</span>
	);
}

function IconButton({
	label,
	active = false,
	danger = false,
	disabled = false,
	onClick,
	children,
}: {
	label: string;
	active?: boolean;
	danger?: boolean;
	disabled?: boolean;
	onClick: () => void;
	children: ReactNode;
}) {
	return (
		<button
			type="button"
			aria-label={label}
			title={label}
			aria-pressed={active}
			disabled={disabled}
			onClick={onClick}
			className={cn(
				"flex h-9 flex-1 items-center justify-center gap-1.5 rounded-lg bg-secondary text-[13px] font-medium hover:bg-accent disabled:opacity-50",
				active && "bg-destructive-subtle text-destructive-text",
				danger && "bg-destructive text-destructive-foreground hover:bg-destructive-hover",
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
			<ul className="flex max-h-64 flex-col gap-1.5 overflow-y-auto">
				{voice.members.map((member) => (
					<MemberRow key={member.id} member={member} />
				))}
				{voice.members.length === 0 && (
					<li className="text-xs text-muted-foreground">
						{voice.connected ? "Só você por aqui." : "Conectando…"}
					</li>
				)}
			</ul>
			<div className="flex gap-2">
				<IconButton
					label={voice.muted ? "Ativar microfone" : "Desativar microfone"}
					active={voice.muted}
					disabled={voice.serverMuted}
					onClick={() => act({ kind: "mute", muted: !voice.muted })}
				>
					{voice.muted ? (
						<MicOffIcon aria-hidden="true" className="size-4" />
					) : (
						<MicIcon aria-hidden="true" className="size-4" />
					)}
				</IconButton>
				<IconButton
					label={voice.deafened ? "Ativar áudio" : "Desativar áudio"}
					active={voice.deafened}
					onClick={() => act({ kind: "deafen", deafened: !voice.deafened })}
				>
					{voice.deafened ? (
						<HeadphoneOffIcon aria-hidden="true" className="size-4" />
					) : (
						<HeadphonesIcon aria-hidden="true" className="size-4" />
					)}
				</IconButton>
				<IconButton label="Sair" danger onClick={() => act({ kind: "leave" })}>
					<LogOutIcon aria-hidden="true" className="size-4" />
				</IconButton>
			</div>
		</>
	);
}

function RoomList({ state }: { state: OverlayState }) {
	if (state.rooms.length === 0)
		return (
			<span className="text-xs text-muted-foreground">
				Nenhuma sala de voz no grupo.
			</span>
		);
	return (
		<ul className="flex max-h-80 flex-col gap-1.5 overflow-y-auto">
			{state.rooms.map((room) => (
				<li key={room.id} className="flex items-center gap-2 rounded-lg bg-secondary/60 px-2.5 py-2">
					<span className="flex min-w-0 flex-1 flex-col">
						<span className="truncate text-[13px] font-semibold">{room.name}</span>
						<span className="truncate text-xs text-muted-foreground">
							{room.people.length === 0
								? "Vazia"
								: room.people.map((person) => person.name).join(", ")}
						</span>
					</span>
					<button
						type="button"
						onClick={() => act({ kind: "join", channelId: room.id })}
						className="h-8 rounded-md bg-primary px-3 text-[13px] font-semibold text-primary-foreground hover:bg-primary/90"
					>
						Entrar
					</button>
				</li>
			))}
		</ul>
	);
}

const AUDIO_OPTIONS = [
	{ id: "application", label: "Do jogo", icon: Volume2Icon },
	{ id: "system", label: "Sistema", icon: Volume2Icon },
	{ id: "off", label: "Sem áudio", icon: VolumeXIcon },
] as const;

function ShareControls({
	state,
	view,
	now,
}: {
	state: OverlayState;
	view: OverlayView;
	now: number;
}) {
	const share = state.share;
	if (share.status !== "active") {
		return (
			<button
				type="button"
				disabled={share.status === "starting" || view.pid === null}
				onClick={() => {
					if (view.pid !== null)
						act({ kind: "share", pid: view.pid, game: view.game });
				}}
				className="flex h-10 items-center justify-center gap-2 rounded-lg bg-gold text-[13px] font-semibold text-black hover:bg-gold/90 disabled:opacity-60"
			>
				<MonitorUpIcon aria-hidden="true" className="size-4" />
				{share.status === "starting"
					? "Começando…"
					: `Transmitir ${view.name ?? "o jogo"}`}
			</button>
		);
	}
	return (
		<>
			<LiveBadge state={state} now={now} />
			{share.title && (
				<span className="truncate text-xs text-muted-foreground">
					{share.title}
				</span>
			)}
			<div role="radiogroup" aria-label="Qualidade" className="flex gap-1">
				{state.qualities.map((quality) => (
					<button
						key={quality.id}
						type="button"
						role="radio"
						aria-checked={share.quality === quality.id}
						title={quality.spec}
						onClick={() => act({ kind: "quality", quality: quality.id })}
						className={cn(
							"h-8 flex-1 rounded-md text-xs font-medium hover:bg-accent",
							share.quality === quality.id
								? "bg-accent text-foreground"
								: "bg-secondary text-muted-foreground",
						)}
					>
						{quality.label}
					</button>
				))}
			</div>
			<div role="radiogroup" aria-label="Áudio" className="flex gap-1">
				{AUDIO_OPTIONS.map((option) => (
					<button
						key={option.id}
						type="button"
						role="radio"
						aria-checked={share.audio === option.id}
						onClick={() => act({ kind: "audio", audio: option.id })}
						className={cn(
							"flex h-8 flex-1 items-center justify-center gap-1 rounded-md text-xs font-medium hover:bg-accent",
							share.audio === option.id
								? "bg-accent text-foreground"
								: "bg-secondary text-muted-foreground",
						)}
					>
						<option.icon aria-hidden="true" className="size-3.5" />
						{option.label}
					</button>
				))}
			</div>
			<div className="flex gap-2">
				<IconButton
					label={share.paused ? "Continuar" : "Pausar"}
					onClick={() => act({ kind: "pause", paused: !share.paused })}
				>
					{share.paused ? (
						<PlayIcon aria-hidden="true" className="size-4" />
					) : (
						<PauseIcon aria-hidden="true" className="size-4" />
					)}
					{share.paused ? "Continuar" : "Pausar"}
				</IconButton>
				<IconButton label="Parar" danger onClick={() => act({ kind: "stop" })}>
					<SquareIcon aria-hidden="true" className="size-4" />
					Parar
				</IconButton>
			</div>
		</>
	);
}

function NotificationCard({
	card,
	showText,
	open,
}: {
	card: Card;
	showText: boolean;
	open: boolean;
}) {
	const body = (
		<>
			<Avatar
				nick={card.person.nick}
				displayName={card.person.displayName}
				size={32}
			/>
			<span className="flex min-w-0 flex-1 flex-col gap-0.5">
				<span className="flex min-w-0 items-baseline gap-1.5">
					<span className="truncate text-sm font-semibold">{card.title}</span>
					<span className="truncate text-xs text-muted-foreground">
						{card.context}
					</span>
					{card.count > 1 && (
						<span className="ml-auto shrink-0 rounded-full bg-gold/15 px-1.5 text-[11px] font-semibold text-gold">
							{card.count} novas
						</span>
					)}
				</span>
				{showText && (
					<span className="line-clamp-2 text-xs leading-[1.45] text-secondary-foreground">
						{card.body}
					</span>
				)}
			</span>
		</>
	);
	const className =
		"flex w-full items-start gap-3 rounded-xl border border-border-strong bg-popover px-3 py-2.5 text-left shadow-toast";
	// No passivo o mouse passa pela janela: o cartão só é clicável com o overlay aberto.
	return open ? (
		<button
			type="button"
			data-slot="overlay-notification"
			className={cn(className, "hover:bg-accent")}
			onClick={() => void notificationOpen(card.target).catch(() => {})}
		>
			{body}
		</button>
	) : (
		<div data-slot="overlay-notification" className={className}>
			{body}
		</div>
	);
}
