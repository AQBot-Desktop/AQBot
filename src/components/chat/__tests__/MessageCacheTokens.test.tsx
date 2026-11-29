import { render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { MessageCacheTokens } from '../MessageCacheTokens';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

describe('MessageCacheTokens', () => {
  it('renders nothing when the provider did not report cache usage', () => {
    const { container } = render(
      <MessageCacheTokens msg={{ prompt_tokens: 1200, cache_read_tokens: null, cache_write_tokens: null }} />,
    );
    expect(container).toBeEmptyDOMElement();
  });

  it('shows cache hit tokens with the hit rate', () => {
    render(
      <MessageCacheTokens msg={{ prompt_tokens: 2000, cache_read_tokens: 1500, cache_write_tokens: null }} />,
    );
    const indicator = screen.getByTestId('message-cache-tokens');
    expect(indicator).toHaveTextContent('1.5k (75%)');
    expect(indicator).toHaveAttribute('aria-label', 'chat.stats.cacheHitTokens');
  });

  it('shows a reported zero hit count', () => {
    render(
      <MessageCacheTokens msg={{ prompt_tokens: 800, cache_read_tokens: 0, cache_write_tokens: 800 }} />,
    );
    expect(screen.getByTestId('message-cache-tokens')).toHaveTextContent('0 (0%)');
  });
});
