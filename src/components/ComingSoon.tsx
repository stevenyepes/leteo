import { Header } from './Header';

interface ComingSoonProps {
  label: string;
}

/* Placeholder for every rail entry that is not built yet. No sample data. */
export function ComingSoon({ label }: ComingSoonProps) {
  return (
    <div className="coming-soon">
      <Header title={label} />
      <div className="coming-soon__body">
        <section className="coming-soon__panel glass-panel">
          <div className="empty-state">
            <p className="empty-state__title">Coming soon</p>
            <p className="coming-soon__hint">This screen is not built yet.</p>
          </div>
        </section>
      </div>
    </div>
  );
}
