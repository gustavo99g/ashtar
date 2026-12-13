/**
 * As qualidades da transmissão, como o cartão do overlay mostra: as mesmas do seletor
 * (`screen-share/model/presets.ts`), mandadas no resumo para o overlay não precisar importar a
 * transmissão.
 */
import { QUALITY_ORDER, QUALITY_PRESETS } from "@/features/screen-share";
import type { OverlayQuality } from "./state";

export const OVERLAY_QUALITIES: OverlayQuality[] = QUALITY_ORDER.map((id) => ({
	id,
	label: QUALITY_PRESETS[id].label,
	spec: QUALITY_PRESETS[id].spec,
	description: QUALITY_PRESETS[id].description,
}));
