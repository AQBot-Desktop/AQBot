import { describe, expect, it } from 'vitest';
import {
  ACP_STARTUP_TIMEOUT_MARKER,
  acpStartupErrorHintKey,
  localizeAcpStatus,
} from '../acpStatus';

const translate = (key: string) => `[${key}]`;

describe('ACP startup error hints', () => {
  it('explains a handshake timeout and keeps the Agent output', () => {
    const raw = `${ACP_STARTUP_TIMEOUT_MARKER} after 120s without an ACP response\nLast output:\nUsage: opencode`;
    expect(acpStartupErrorHintKey(raw)).toBe('agentPage.agentStartupTimeoutHint');
    expect(localizeAcpStatus(raw, translate))
      .toBe(`[agentPage.agentStartupTimeoutHint]\n${raw}`);
  });

  it('explains a missing command on every platform', () => {
    for (const raw of [
      'agent process exited: failed to start `opencode`: No such file or directory (os error 2)',
      'program not found',
      'The system cannot find the file specified. (os error 2)',
    ]) {
      expect(acpStartupErrorHintKey(raw)).toBe('agentPage.agentCommandNotFoundHint');
    }
  });

  it('leaves unrelated errors untouched', () => {
    expect(acpStartupErrorHintKey('maximum concurrent ACP processes reached (2)')).toBeNull();
    expect(localizeAcpStatus('Session expired upstream', translate)).toBe('Session expired upstream');
  });
});
