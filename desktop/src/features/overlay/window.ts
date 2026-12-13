/**
 * A porta da página do overlay (`overlay.html`), separada do `index.ts`: o index traz a ponte da
 * janela principal, que puxa a voz e a transmissão. Pelo index, as duas entradas do build
 * dividiriam esses módulos em chunks diferentes (o mesmo caso da `notifications/window.ts`).
 */
export { OverlayRoot } from "./components/OverlayRoot";
