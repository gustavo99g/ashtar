/**
 * Põe na página o `__TAURI_INTERNALS__` que o Tauri poria, para o `@tauri-apps/api` funcionar sem
 * mudança. Os comandos e os eventos vão ao `main.cjs`, que fala com o Rust.
 */
"use strict";

const { contextBridge, ipcRenderer } = require("electron");

contextBridge.executeInMainWorld({
	func: installTauri,
	args: [
		{
			invoke: (cmd, payload, headers) =>
				ipcRenderer.invoke("shell:invoke", cmd, payload, headers),
			listen: (event) => ipcRenderer.send("shell:listen", event),
			onEvent: (handler) =>
				ipcRenderer.on("shell:event", (_event, name, payload) =>
					handler(name, payload),
				),
			onChannel: (handler) =>
				ipcRenderer.on("shell:channel", (_event, id, message) =>
					handler(id, message),
				),
		},
	],
});

/** Roda na página, sem acesso ao que está fora dela: só ao `bridge`. */
function installTauri(bridge) {
	let lastId = 0;
	/** Os callbacks por número: os dos `Channel` e os de quem escuta um evento. */
	const callbacks = new Map();
	/** Quem escuta cada evento: nome → (número → número do callback). */
	const listeners = new Map();
	/** Os eventos da própria janela, que não vêm do Rust. */
	const isWindowEvent = (name) => name.startsWith("tauri://");

	const nextId = () => (lastId = (lastId + 1) >>> 0);
	const runCallback = (id, data) => callbacks.get(id)?.(data);

	bridge.onChannel(runCallback);
	bridge.onEvent((event, payload) => {
		for (const [id, handler] of listeners.get(event) ?? []) {
			runCallback(handler, { event, id, payload });
		}
	});

	const local = {
		"plugin:event|listen": ({ event, handler }) => {
			if (!listeners.has(event)) {
				listeners.set(event, new Map());
				if (!isWindowEvent(event)) bridge.listen(event);
			}
			const id = nextId();
			listeners.get(event).set(id, handler);
			return id;
		},
		"plugin:event|unlisten": ({ event, eventId }) => {
			unregisterListener(event, eventId);
			return null;
		},
	};

	function unregisterListener(event, eventId) {
		const handler = listeners.get(event)?.get(eventId);
		if (handler === undefined) return;
		listeners.get(event).delete(eventId);
		callbacks.delete(handler);
	}

	/** O mesmo que o Tauri faz com os argumentos: os `Channel` viram o número deles. */
	function toJson(payload) {
		const text = JSON.stringify(payload, (_key, value) => {
			if (value instanceof Map) return Object.fromEntries(value);
			if (value instanceof Uint8Array) return Array.from(value);
			if (value instanceof ArrayBuffer) return Array.from(new Uint8Array(value));
			if (value && typeof value === "object" && "__TAURI_TO_IPC_KEY__" in value) {
				return value.__TAURI_TO_IPC_KEY__();
			}
			return value;
		});
		return JSON.parse(text);
	}

	async function invoke(cmd, payload = {}, options) {
		if (local[cmd]) return local[cmd](payload);
		let body;
		if (payload instanceof ArrayBuffer) body = payload;
		else if (ArrayBuffer.isView(payload)) {
			const { buffer, byteOffset, byteLength } = payload;
			body = buffer.slice(byteOffset, byteOffset + byteLength);
		} else body = toJson(payload);

		const headers = [...new Headers(options?.headers ?? {})];
		const { ok, value } = await bridge.invoke(cmd, body, headers);
		if (!ok) throw value;
		return value;
	}

	const define = (name, value) =>
		Object.defineProperty(window, name, { value, enumerable: false });
	define("isTauri", true);
	define("__TAURI_INTERNALS__", {
		metadata: {
			currentWindow: { label: "main" },
			currentWebview: { label: "main", windowLabel: "main" },
		},
		invoke,
		transformCallback(callback, once = false) {
			const id = nextId();
			callbacks.set(id, (data) => {
				if (once) callbacks.delete(id);
				return callback?.(data);
			});
			return id;
		},
		unregisterCallback: (id) => callbacks.delete(id),
		runCallback,
		callbacks,
		convertFileSrc: (file, scheme = "asset") =>
			`${scheme}://localhost/${encodeURIComponent(file)}`,
	});
	define("__TAURI_EVENT_PLUGIN_INTERNALS__", { unregisterListener });
}
