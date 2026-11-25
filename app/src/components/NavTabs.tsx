import React from 'react';
import './NavTabs.css';

export type Route = 'monitor' | 'record' | 'replay';

const TABS: { route: Route; href: string; label: string; title: string }[] = [
  { route: 'monitor', href: '#/', label: 'Live monitor', title: 'Live data from the device' },
  { route: 'record', href: '#/record', label: '● Recorder', title: 'Record raw signals from the device to disk' },
  { route: 'replay', href: '#/replay', label: '▶ Replay', title: 'Replay recorded data (not live)' },
];

export const NavTabs: React.FC<{ current: Route }> = ({ current }) => (
  <nav className="nav-tabs">
    {TABS.map((t) => (
      <a
        key={t.route}
        href={t.href}
        title={t.title}
        className={`nav-tab ${t.route} ${t.route === current ? 'current' : ''}`}
      >
        {t.label}
      </a>
    ))}
  </nav>
);
