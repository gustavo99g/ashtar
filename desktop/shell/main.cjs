/**
 * A janela do Ashtar no Linux. Quem abre este processo é o app (`src-tauri/src/shell/mod.rs`), que
 * continua com todo o resto: a bandeja, a conta, os arquivos, a transmissão. Aqui ficam só a
 * janela e a ponte entre a interface e ele, pelo socket que chega na entrada padrão.
 *
 * A interface é a mesma do Windows e não sabe que está no Electron: o `preload.cjs` põe na página o
 * mesmo `__TAURI_INTERNALS__` que o Tauri poria.
 */
"use strict";

const {
	app,
	BrowserWindow,
	ipcMain,
	Menu,
	net: web,
	protocol,
	session,
} = require("electron");
const fs = require("node:fs");
const net = require("node:net");
const path = require("node:path");
const { pathToFileURL } = require("node:url");
const { decoder, encode } = require("./frame.cjs");

const { ASHTAR_SHELL_URL, ASHTAR_SHELL_DIST, ASHTAR_SHELL_DATA } = process.env;
const ID = process.env.ASHTAR_SHELL_ID;
const HIDDEN = process.env.ASHTAR_SHELL_HIDDEN === "1";
/** Em desenvolvimento, o Vite; no app instalado, os arquivos do pacote na origem do Tauri. */
const PAGE = ASHTAR_SHELL_URL || "tauri://localhost/";
const ORIGIN = new URL(PAGE).host;
const BOUNDS_FILE = path.join(ASHTAR_SHELL_DATA ?? "", "janela.json");

if (!ID || !ASHTAR_SHELL_DATA) {
	console.error("O Ashtar abre esta janela sozinho: rode o ashtar.");
	process.exit(1);
}

app.setName("Ashtar");
// O `app_id` da janela no Wayland: é por ele que a barra acha o ícone, no `.desktop` do pacote.
app.setDesktopName(`${ID}.desktop`);
app.setPath("userData", ASHTAR_SHELL_DATA);
// A pessoa já entrou na sala pelo botão: o som dos outros não espera outro clique.
app.commandLine.appendSwitch("autoplay-policy", "no-user-gesture-required");
protocol.registerSchemesAsPrivileged([
	{
		scheme: "tauri",
		privileges: {
			standard: true,
			secure: true,
			supportFetchAPI: true,
			stream: true,
		},
	},
]);

/** @type {BrowserWindow | null} */
let window = null;
let quitting = false;

/* ---- O socket com o Rust ---- */

const socket = new net.Socket({ fd: 0, readable: true, writable: true });
/** Quem espera cada resposta, pelo número do pedido. */
const waiting = new Map();
let lastId = 0;

socket.on(
	"data",
	decoder((message, body) => {
		// Sem `value`, o valor são os bytes do corpo. A cópia solta o pedaço grande do socket.
		const value = "value" in message ? message.value : new Uint8Array(body).buffer;
		switch (message.t) {
			case "response": {
				waiting.get(message.id)?.({ ok: message.ok, value });
				waiting.delete(message.id);
				break;
			}
			case "channel":
				toPage("shell:channel", message.id, { message: value, index: message.index });
				break;
			case "event":
				toPage("shell:event", message.event, value);
				break;
			case "front":
				front();
				break;
		}
	}),
);
// O app fechou (o "Sair" da bandeja, uma atualização): a janela vai junto.
socket.on("close", quit);
socket.on("error", quit);

function quit() {
	quitting = true;
	app.quit();
}

function toPage(channel, ...args) {
	if (window && !window.isDestroyed()) window.webContents.send(channel, ...args);
}

ipcMain.handle("shell:invoke", (event, cmd, payload, headers) => {
	if (!fromApp(event)) throw new Error("página desconhecida");
	const own = WINDOW_COMMANDS[cmd];
	if (own) return { ok: true, value: own(payload) ?? null };

	return new Promise((resolve) => {
		const id = (lastId = (lastId + 1) >>> 0);
		waiting.set(id, resolve);
		const raw = payload instanceof ArrayBuffer;
		socket.write(
			encode(
				{ t: "invoke", id, cmd, headers, ...(raw ? {} : { payload }) },
				raw ? Buffer.from(payload) : undefined,
			),
		);
	});
});

ipcMain.on("shell:listen", (event, name) => {
	if (fromApp(event)) socket.write(encode({ t: "listen", event: name }));
});

/** Se o pedido veio da página do app, e não de outra que tenha aberto na janela. */
function fromApp(event) {
	return event.senderFrame !== null && isApp(event.senderFrame.url);
}

function isApp(url) {
	try {
		const { protocol: scheme, host } = new URL(url);
		return host === ORIGIN && scheme === new URL(PAGE).protocol;
	} catch {
		return false;
	}
}

/* ---- A janela ---- */

/** Os comandos do Tauri sobre a janela: a de verdade é esta, e não a escondida do Rust. */
const WINDOW_COMMANDS = {
	"plugin:window|minimize": () => window?.minimize(),
	"plugin:window|toggle_maximize": () =>
		window?.isMaximized() ? window.unmaximize() : window?.maximize(),
	"plugin:window|close": () => window?.close(),
	"plugin:window|set_focus": () => window?.focus(),
	"plugin:window|is_maximized": () => window?.isMaximized() ?? false,
	"plugin:window|is_minimized": () => window?.isMinimized() ?? false,
	"plugin:window|is_fullscreen": () => window?.isFullScreen() ?? false,
	set_stage_fullscreen: ({ on }) => window?.setFullScreen(on),
};

function front() {
	if (!window) return;
	if (window.isMinimized()) window.restore();
	window.show();
	window.focus();
}

function savedBounds() {
	try {
		return JSON.parse(fs.readFileSync(BOUNDS_FILE, "utf8"));
	} catch {
		// A primeira abertura, ou um arquivo estragado: vale o tamanho padrão.
		return {};
	}
}

function saveBounds() {
	if (!window) return;
	const { width, height } = window.getNormalBounds();
	try {
		fs.writeFileSync(
			BOUNDS_FILE,
			JSON.stringify({ width, height, maximized: window.isMaximized() }),
		);
	} catch (error) {
		console.warn("não foi possível gravar o tamanho da janela:", error);
	}
}

function createWindow() {
	const { width = 1440, height = 900, maximized = false } = savedBounds();
	window = new BrowserWindow({
		title: "Ashtar",
		width,
		height,
		// Menor que no Windows: um compositor em mosaico dá a largura que quer, e cortaria a borda.
		minWidth: 720,
		minHeight: 480,
		frame: false,
		show: false,
		backgroundColor: "#0b1020",
		webPreferences: {
			preload: path.join(__dirname, "preload.cjs"),
			contextIsolation: true,
			sandbox: true,
			nodeIntegration: false,
			// Escondida na bandeja, a sala continua: os temporizadores não podem parar.
			backgroundThrottling: false,
		},
	});

	const resized = () => {
		const [w, h] = window.getContentSize();
		toPage("shell:event", "tauri://resize", { width: w, height: h });
	};
	for (const name of [
		"resize",
		"maximize",
		"unmaximize",
		"minimize",
		"restore",
		"enter-full-screen",
		"leave-full-screen",
	]) {
		window.on(name, resized);
	}
	// Fechar esconde na bandeja, como no Windows (`tray.rs`); só o "Sair" encerra.
	window.on("close", (event) => {
		saveBounds();
		if (quitting) return;
		event.preventDefault();
		window.hide();
	});
	window.on("closed", () => {
		window = null;
	});

	const page = window.webContents;
	// A interface abre links pelo comando do app; nada navega nem abre outra janela por aqui.
	page.setWindowOpenHandler(() => ({ action: "deny" }));
	page.on("will-navigate", (event) => {
		if (!isApp(event.url)) event.preventDefault();
	});
	page.on("render-process-gone", (_event, { reason }) => {
		console.error("a página caiu:", reason);
		if (!quitting) page.reload();
	});
	page.on("dom-ready", () => {
		void page.insertCSS(
			"[data-tauri-drag-region]{-webkit-app-region:drag}" +
				"[data-tauri-drag-region] :is(button,input,a){-webkit-app-region:no-drag}",
		);
	});

	// Sem esperar o `ready-to-show`: no Wayland uma janela escondida não desenha, e ele não vem.
	if (!HIDDEN) {
		if (maximized) window.maximize();
		window.show();
	}
	void window.loadURL(PAGE);
}

/* ---- A página e as permissões ---- */

/** Os arquivos da interface no app instalado. */
function serveDist() {
	const root = path.resolve(ASHTAR_SHELL_DIST ?? "");
	protocol.handle("tauri", (request) => {
		const { host, pathname } = new URL(request.url);
		if (host !== "localhost") return new Response(null, { status: 404 });
		// O `normalize` a partir da raiz corta os `..`: nada sai da pasta.
		const name = path.posix.normalize(`/${decodeURIComponent(pathname)}`);
		// As rotas da interface não são arquivos: valem o `index.html`.
		const found = path.join(root, path.extname(name) ? name : "index.html");
		return web.fetch(pathToFileURL(found).href);
	});
}

/** O microfone e a câmera sem pergunta, como o `permissions.rs`; e só para as páginas do app. */
const ALLOWED = new Set([
	"media",
	"speaker-selection",
	"clipboard-read",
	"clipboard-sanitized-write",
	"fullscreen",
]);

app.whenReady().then(() => {
	if (!ASHTAR_SHELL_URL) serveDist();
	Menu.setApplicationMenu(null);
	session.defaultSession.setPermissionRequestHandler(
		(contents, permission, answer) =>
			answer(ALLOWED.has(permission) && isApp(contents.getURL())),
	);
	session.defaultSession.setPermissionCheckHandler(
		(_contents, permission, origin) => ALLOWED.has(permission) && isApp(origin),
	);
	createWindow();
});

app.on("before-quit", () => {
	quitting = true;
});
