/**
 * Prompt-cache breakdown derived from normalized token usage.
 *
 * `promptTokens` is always the total input (cached + uncached). Providers that
 * do not report cache usage leave `cacheReadTokens` null, in which case no
 * breakdown is shown rather than a misleading zero.
 */
export interface TokenCacheBreakdown {
  /** Input tokens served from the prompt cache. */
  hit: number;
  /** Input tokens not served from the prompt cache. */
  miss: number;
  /** Input tokens written into the prompt cache (subset of `miss`), when reported. */
  write: number | null;
  /** hit / (hit + miss), in [0, 1]; null when there was no input. */
  hitRate: number | null;
}

export function getTokenCacheBreakdown(
  promptTokens: number | null | undefined,
  cacheReadTokens: number | null | undefined,
  cacheWriteTokens?: number | null,
): TokenCacheBreakdown | null {
  if (promptTokens == null || cacheReadTokens == null) return null;
  const hit = Math.max(0, Math.min(cacheReadTokens, promptTokens));
  const miss = Math.max(0, promptTokens - hit);
  const total = hit + miss;
  return {
    hit,
    miss,
    write: cacheWriteTokens == null ? null : Math.max(0, cacheWriteTokens),
    hitRate: total > 0 ? hit / total : null,
  };
}

/** Format a hit rate in [0, 1] as a whole-number percentage, e.g. `78%`. */
export function formatCacheHitRate(hitRate: number): string {
  return `${Math.round(hitRate * 100)}%`;
}
