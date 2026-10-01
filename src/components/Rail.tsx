import { NAV_ITEMS, type NavId } from '../nav';
import { BrandMark } from './icons';

interface RailProps {
  active: NavId;
  onSelect: (id: NavId) => void;
}

export function Rail({ active, onSelect }: RailProps) {
  return (
    <nav className="rail" aria-label="Primary">
      <div className="rail__brand">
        <BrandMark size={22} className="rail__brand-mark" />
        <span className="rail__wordmark">Leteo</span>
      </div>
      <ul className="rail__list">
        {NAV_ITEMS.map(({ id, label, icon: Icon }) => (
          <li key={id}>
            <button
              type="button"
              className="rail__item"
              aria-current={id === active ? 'page' : undefined}
              onClick={() => onSelect(id)}
            >
              <Icon className="rail__icon" />
              <span>{label}</span>
            </button>
          </li>
        ))}
      </ul>
    </nav>
  );
}
