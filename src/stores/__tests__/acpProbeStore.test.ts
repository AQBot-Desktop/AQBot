import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { AgentProbeResult } from '@/types/acp';

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));

vi.mock('@/lib/invoke', () => ({ invoke: invokeMock, listen: vi.fn() }));

import { useAcpProbeStore } from '../acpProbeStore';

const found: AgentProbeResult = {
  agentId: 'opencode',
  available: true,
  command: 'opencode acp',
  resolvedPath: '/home/user/.opencode/bin/opencode',
  message: 'Found',
};
const missing: AgentProbeResult = {
  agentId: 'pi',
  available: false,
  command: 'pi-acp',
  resolvedPath: null,
  message: 'missing',
};

describe('acpProbeStore', () => {
  beforeEach(() => {
    invokeMock.mockReset();
    useAcpProbeStore.setState({ results: {}, probing: {} });
  });

  it('stores every result from probeAll by agent id', async () => {
    invokeMock.mockResolvedValueOnce([found, missing]);
    await useAcpProbeStore.getState().probeAll();

    expect(invokeMock).toHaveBeenCalledWith('acp_probe_all');
    expect(useAcpProbeStore.getState().results).toEqual({ opencode: found, pi: missing });
  });

  it('tracks a single probe and clears the busy flag on failure', async () => {
    invokeMock.mockResolvedValueOnce(missing);
    await expect(useAcpProbeStore.getState().probeAgent('pi')).resolves.toEqual(missing);
    expect(invokeMock).toHaveBeenCalledWith('acp_probe_agent', { agentId: 'pi' });

    invokeMock.mockRejectedValueOnce(new Error('agent `x` not configured'));
    await expect(useAcpProbeStore.getState().probeAgent('x')).resolves.toBeNull();
    expect(useAcpProbeStore.getState().probing).toEqual({ pi: false, x: false });
  });

  it('forgets a removed agent', async () => {
    invokeMock.mockResolvedValueOnce([found, missing]);
    await useAcpProbeStore.getState().probeAll();
    useAcpProbeStore.getState().forget('pi');
    expect(useAcpProbeStore.getState().results).toEqual({ opencode: found });
  });
});
