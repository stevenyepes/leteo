import { useState } from 'react';
import { ComingSoon } from './components/ComingSoon';
import { Overview } from './components/Overview';
import { Rail } from './components/Rail';
import type { VolumeOption } from './components/VolumePicker';
import { NAV_ITEMS, type NavId } from './nav';

// Empty until Volume detection lands; the rail shows its honest empty state.
const volumes: readonly VolumeOption[] = [];

function App() {
  const [active, setActive] = useState<NavId>('overview');
  const label = NAV_ITEMS.find((item) => item.id === active)?.label ?? active;

  return (
    <div className="app-shell">
      <Rail active={active} onSelect={setActive} volumes={volumes} />
      <main className="app-content">
        {active === 'overview' ? <Overview /> : <ComingSoon label={label} />}
      </main>
    </div>
  );
}

export default App;
