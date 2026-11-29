import { Tooltip, theme } from 'antd';
import { DatabaseZap } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import type { Message } from '@/types';
import { formatCacheHitRate, getTokenCacheBreakdown } from '@/lib/tokenCacheBreakdown';
import { formatTokenCount } from '../gateway/tokenFormat';

type CacheUsageMessage = Pick<Message, 'prompt_tokens' | 'cache_read_tokens' | 'cache_write_tokens'>;

/**
 * Compact prompt-cache indicator for an assistant message's stats row.
 * Renders nothing when the provider did not report cache usage.
 */
export function MessageCacheTokens({ msg }: { msg: CacheUsageMessage }) {
  const { t } = useTranslation();
  const { token } = theme.useToken();
  const breakdown = getTokenCacheBreakdown(msg.prompt_tokens, msg.cache_read_tokens, msg.cache_write_tokens);
  if (!breakdown) return null;

  const rows: Array<{ label: string; value: string }> = [
    { label: t('chat.stats.cacheHitTokens'), value: `${breakdown.hit.toLocaleString()} tokens` },
    { label: t('chat.stats.cacheMissTokens'), value: `${breakdown.miss.toLocaleString()} tokens` },
  ];
  if (breakdown.write != null) {
    rows.push({ label: t('chat.stats.cacheWriteTokens'), value: `${breakdown.write.toLocaleString()} tokens` });
  }
  if (breakdown.hitRate != null) {
    rows.push({ label: t('chat.stats.cacheHitRate'), value: formatCacheHitRate(breakdown.hitRate) });
  }

  const tooltip = (
    <div style={{ display: 'grid', gridTemplateColumns: 'auto auto', columnGap: 16, rowGap: 2, fontSize: 12 }}>
      {rows.map((row) => (
        <div key={row.label} style={{ display: 'contents' }}>
          <span>{row.label}</span>
          <span style={{ textAlign: 'right', fontVariantNumeric: 'tabular-nums' }}>{row.value}</span>
        </div>
      ))}
    </div>
  );

  return (
    <Tooltip title={tooltip}>
      <span
        aria-label={t('chat.stats.cacheHitTokens')}
        data-testid="message-cache-tokens"
        style={{ display: 'inline-flex', alignItems: 'center', gap: 2, cursor: 'default', color: token.colorTextDescription }}
      >
        <DatabaseZap size={10} />
        {formatTokenCount(breakdown.hit)}
        {breakdown.hitRate != null && ` (${formatCacheHitRate(breakdown.hitRate)})`}
      </span>
    </Tooltip>
  );
}
