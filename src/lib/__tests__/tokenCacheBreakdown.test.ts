import { describe, expect, it } from 'vitest';
import { formatCacheHitRate, getTokenCacheBreakdown } from '../tokenCacheBreakdown';

describe('getTokenCacheBreakdown', () => {
  it('returns null when the provider did not report cache usage', () => {
    expect(getTokenCacheBreakdown(1000, null)).toBeNull();
    expect(getTokenCacheBreakdown(1000, undefined)).toBeNull();
    expect(getTokenCacheBreakdown(null, 100)).toBeNull();
  });

  it('splits input into cache hit and miss', () => {
    expect(getTokenCacheBreakdown(2000, 1500, 200)).toEqual({
      hit: 1500,
      miss: 500,
      write: 200,
      hitRate: 0.75,
    });
  });

  it('keeps a reported zero hit count', () => {
    expect(getTokenCacheBreakdown(800, 0)).toEqual({ hit: 0, miss: 800, write: null, hitRate: 0 });
  });

  it('clamps inconsistent counts instead of producing negatives', () => {
    expect(getTokenCacheBreakdown(100, 150)).toEqual({ hit: 100, miss: 0, write: null, hitRate: 1 });
  });

  it('has no hit rate without input', () => {
    expect(getTokenCacheBreakdown(0, 0)?.hitRate).toBeNull();
  });
});

describe('formatCacheHitRate', () => {
  it('formats as a whole percentage', () => {
    expect(formatCacheHitRate(0.756)).toBe('76%');
    expect(formatCacheHitRate(0)).toBe('0%');
  });
});
