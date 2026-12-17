/**
 * O que falta no jsdom. Roda antes do `setup.ts`, porque o React lê isto quando carrega.
 */

// Sem `AnimationEvent`, o React escuta `webkitAnimationEnd` no lugar de `animationend` e o
// `onAnimationEnd` nunca dispara nos testes (a barra de tempo do aviso depende dele).
if (!("AnimationEvent" in window)) {
	class AnimationEvent extends Event {
		readonly animationName: string;
		readonly elapsedTime: number;
		readonly pseudoElement: string;

		constructor(type: string, init: AnimationEventInit = {}) {
			super(type, init);
			this.animationName = init.animationName ?? "";
			this.elapsedTime = init.elapsedTime ?? 0;
			this.pseudoElement = init.pseudoElement ?? "";
		}
	}
	Object.defineProperty(window, "AnimationEvent", {
		value: AnimationEvent,
		writable: true,
	});
}

// O jsdom não tem WebRTC. O app confere o `RTCPeerConnection` para dizer que a voz não funciona
// no WebKitGTK sem WebRTC (ADR 0041); nos testes a voz existe, com o LiveKit de mentira de cada um.
if (!("RTCPeerConnection" in window)) {
	Object.defineProperty(window, "RTCPeerConnection", {
		value: class RTCPeerConnection {},
		writable: true,
		configurable: true,
	});
}
