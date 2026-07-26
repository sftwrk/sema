import { MODE_LABELS } from "../types";
import type { ViewMode } from "../types";

/** Rail order is also the `1`-`8` keyboard order; App imports it rather than restating it. */
export const MODE_ORDER: Array<{ id: ViewMode; glyph: string; hint: string }> = [
  { id: "Form", glyph: "01", hint: "Finished exterior" },
  { id: "Structure", glyph: "02", hint: "Physical architecture" },
  { id: "Circuit", glyph: "03", hint: "Power and data" },
  { id: "Motion", glyph: "04", hint: "Drive dynamics" },
  { id: "Flow", glyph: "05", hint: "Panel-solved aerodynamics" },
  { id: "Build", glyph: "06", hint: "Assembly process" },
  { id: "Sema", glyph: "07", hint: "Equations and models" },
  { id: "Evidence", glyph: "08", hint: "Lineage and export" },
];

export function ModeRail({ mode, onChange }: { mode: ViewMode; onChange: (mode: ViewMode) => void }) {
  return (
    <nav className="mode-rail" aria-label="Vehicle views">
      {MODE_ORDER.map((item, index) => (
        <button
          className={item.id === mode ? "mode-button active" : "mode-button"}
          key={item.id}
          onClick={() => onChange(item.id)}
          aria-current={item.id === mode ? "page" : undefined}
          title={`${MODE_LABELS[item.id]} — ${item.hint} (${index + 1})`}
        >
          <span className="mode-glyph" aria-hidden="true">{item.glyph}</span>
          <span className="mode-copy"><strong>{MODE_LABELS[item.id]}</strong><small>{item.hint}</small></span>
        </button>
      ))}
    </nav>
  );
}

/** The rail collapses; this is the way back to any other mode while it is hidden. */
export function ModeMiniRail({ mode, onChange }: { mode: ViewMode; onChange: (mode: ViewMode) => void }) {
  return (
    <div className="mode-mini" role="group" aria-label="Vehicle views">
      {MODE_ORDER.map((item, index) => (
        <button
          key={item.id}
          className={item.id === mode ? "active" : ""}
          aria-current={item.id === mode ? "page" : undefined}
          onClick={() => onChange(item.id)}
          title={`${MODE_LABELS[item.id]} — ${item.hint} (${index + 1})`}
        >
          <span aria-hidden="true">{item.glyph}</span>
          <span className="sr-only">{MODE_LABELS[item.id]}</span>
        </button>
      ))}
    </div>
  );
}
