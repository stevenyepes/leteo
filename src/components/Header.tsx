interface HeaderProps {
  title: string;
  version?: string;
}

export function Header({ title, version }: HeaderProps) {
  return (
    <header className="page-header">
      <h1 className="page-header__title">{title}</h1>
      {version ? <span className="page-header__version mono">v{version}</span> : null}
    </header>
  );
}
