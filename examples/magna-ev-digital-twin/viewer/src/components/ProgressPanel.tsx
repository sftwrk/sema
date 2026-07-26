import type { LiveStatus } from "../types";

export function ProgressPanel({ status, onClose }: { status: LiveStatus; onClose: () => void }) {
  const average = Math.round(status.progress.reduce((sum, item) => sum + item.percent, 0) / status.progress.length);
  return (
    <aside className="progress-panel" aria-label="Implementation progress">
      <header>
        <div><span className="eyebrow">LIVE BUILD</span><h2>Implementation progress</h2></div>
        <button className="icon-button" onClick={onClose} aria-label="Close progress">×</button>
      </header>
      <div className="progress-total"><strong>{average}%</strong><span>bounded research demo</span></div>
      <div className="progress-list">
        {status.progress.map((item) => (
          <div className="progress-item" key={item.id}>
            <div><strong>{item.label}</strong><span>{item.state}</span></div>
            <output>{item.percent}%</output>
            <div className="progress-track"><i style={{ width: `${item.percent}%` }} /></div>
          </div>
        ))}
      </div>
      <section className="truth-note">
        <strong>Truth boundary</strong>
        <p>The Sema/UI prototype is live, but the physical vehicle remains blocked while the approved public-source geometry, product structure, E/E, material, mass, and process reconstruction is ingested. Governing CFD, robot feasibility, accessibility, and engineering export gates also remain open.</p>
      </section>
    </aside>
  );
}
