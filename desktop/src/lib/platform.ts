/**
 * O que o WebView deste sistema oferece (ADR 0041). No Windows, o WebView2 tem tudo; no Linux, o
 * WebKitGTK das distribuições vem sem WebRTC, e a voz e as transmissões não funcionam.
 */

/** O aviso de quando a voz não funciona aqui, ou `null` quando funciona. */
export const VOICE_UNSUPPORTED =
	"A voz ainda não funciona no Linux: o navegador embutido do sistema vem sem WebRTC. O chat funciona normalmente.";

/** Se este WebView tem WebRTC, que a voz, as ligações e as transmissões usam. */
export function hasWebRtc(): boolean {
	return typeof window !== "undefined" && "RTCPeerConnection" in window;
}
