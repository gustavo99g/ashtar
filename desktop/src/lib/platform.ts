/**
 * O que muda de um sistema para outro. No Windows a interface roda no WebView2; no Linux, no
 * Electron (ADR 0042), com o WebKitGTK do sistema de reserva, que vem sem WebRTC.
 */

/** Se o app está no Linux. */
export function isLinux(): boolean {
	return (
		typeof navigator !== "undefined" && navigator.userAgent.includes("X11; Linux")
	);
}

/** Como a interface chama o sistema: "o Windows" lá, "o sistema" no Linux. */
export const SYSTEM_NAME = isLinux() ? "sistema" : "Windows";

/** O aviso de quando a voz não funciona aqui, ou `null` quando funciona. */
export const VOICE_UNSUPPORTED =
	"A voz precisa do Electron, e o Ashtar abriu sem ele. No Arch, instale o pacote electron e abra o Ashtar de novo. O chat funciona normalmente.";

/** Se este WebView tem WebRTC, que a voz, as ligações e as transmissões usam. */
export function hasWebRtc(): boolean {
	return typeof window !== "undefined" && "RTCPeerConnection" in window;
}
