import { t } from '../i18n';
import type { PluginTab } from '../plugins/types';

export function notificationCount(tabs: PluginTab[]) {
  return tabs
    .filter((tab) => tab.isOpen)
    .reduce(
      (sum, tab) =>
        sum + Object.values(tab.notifications ?? {}).reduce((count, value) => count + value, 0),
      0,
    );
}

export function NotificationBadge({ count }: { count: number }) {
  if (!count) return null;
  return (
    <span
      className="notification-badge"
      title={t('{value0} unread notifications', { value0: String(count) })}
      aria-label={t('{value0} unread notifications', { value0: String(count) })}
    >
      {count > 99 ? '99+' : count}
    </span>
  );
}
