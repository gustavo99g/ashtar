import type { ReactNode } from "react";
import type { Quality } from "@/lib/tauri/commands";
import { cn } from "@/lib/utils";
import { QUALITY_ORDER, QUALITY_PRESETS } from "../model/presets";

export function SectionLabel({ children }: { children: ReactNode }) {
	return (
		<span className="text-xs font-bold tracking-[0.06em] text-muted-foreground uppercase">
			{children}
		</span>
	);
}

/** Os presets de qualidade no seletor de fonte. */
export function QualityChoice({
	value,
	onChange,
}: {
	value: Quality;
	onChange: (next: Quality) => void;
}) {
	return (
		<div className="flex flex-col gap-2.5">
			<SectionLabel>Qualidade</SectionLabel>
			<div role="group" aria-label="Qualidade" className="flex gap-2">
				{QUALITY_ORDER.map((option) => {
					const preset = QUALITY_PRESETS[option];
					const on = option === value;
					return (
						<button
							key={option}
							type="button"
							aria-pressed={on}
							onClick={() => onChange(option)}
							className={cn(
								"flex h-15 flex-1 flex-col items-center justify-center gap-[3px] rounded-lg border-2 transition-colors",
								on
									? "border-ring bg-secondary"
									: "border-border hover:bg-secondary",
							)}
						>
							<span
								className={cn(
									"text-[13px] font-semibold",
									on ? "text-foreground" : "text-muted-foreground",
								)}
							>
								{preset.label}
							</span>
							<span className="font-mono text-[11px] text-muted-foreground">
								{preset.spec}
							</span>
						</button>
					);
				})}
			</div>
			<span className="text-xs leading-normal text-muted-foreground">
				{QUALITY_PRESETS[value].description}
			</span>
		</div>
	);
}
