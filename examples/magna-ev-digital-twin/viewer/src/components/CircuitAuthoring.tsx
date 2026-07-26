import { useState } from "react";
import type { CircuitAuthoringResult } from "../types";

interface CircuitAuthoringProps {
  result: CircuitAuthoringResult | null;
  busy: boolean;
  onCompile: (description: string) => void;
}

export function CircuitAuthoring({ result, busy, onCompile }: CircuitAuthoringProps) {
  const [surface, setSurface] = useState<"Natural" | "Formal">("Natural");
  const [description, setDescription] = useState("Connect the 800 V battery to both inverters through protected CircuitFrame conductors");

  return (
    <section className="inspector-section authoring-workbench">
      <div className="section-heading"><h3>Circuit authoring</h3><span>{result ? (result.accepted ? "compiled" : "rejected") : "bounded"}</span></div>
      <div className="surface-tabs" role="tablist" aria-label="Authoring language">
        {(["Natural", "Formal"] as const).map((item) => <button role="tab" aria-selected={surface === item} className={surface === item ? "active" : ""} onClick={() => setSurface(item)} key={item}>{item}</button>)}
      </div>
      {surface === "Natural" ? (
        <>
          <textarea value={description} maxLength={2048} onChange={(event) => setDescription(event.target.value)} aria-label="Natural language circuit description" />
          <button className="primary-action" disabled={busy || description.trim().length === 0} onClick={() => onCompile(description)}>{busy ? "Compiling…" : "Compile to typed Sema"}</button>
          <small className="authoring-hint">Supported bounded intents are explicit. Unknown topology fails visibly rather than being invented.</small>
        </>
      ) : (
        <div className="formal-output">
          <pre>{result?.formal_sema || "Compile a natural description to inspect the generated typed NetDefinition."}</pre>
          {result?.accepted && <><h4>Requirements</h4><ul>{result.requirements.map((item) => <li key={item}>{item}</li>)}</ul><h4>Assumptions</h4><ul>{result.assumptions.map((item) => <li key={item}>{item}</li>)}</ul></>}
          {result && !result.accepted && <ul className="diagnostics">{result.diagnostics.map((item) => <li key={item}>{item}</li>)}</ul>}
        </div>
      )}
    </section>
  );
}
