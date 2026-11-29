import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { AcpAgentsFile, AgentProbeResult, ConfiguredAgent } from '@/types/acp';

const mocks = vi.hoisted(() => ({
  upsertCustom: vi.fn(),
  probeAgent: vi.fn(),
  probeAll: vi.fn(),
  forget: vi.fn(),
  warning: vi.fn(),
  success: vi.fn(),
  probeResults: {} as Record<string, AgentProbeResult>,
}));

const config: AcpAgentsFile = {
  general: {
    idleTimeoutSecs: 1800,
    maxConcurrentProcesses: 0,
    permissionDefault: 'default',
    registryRefresh: 'on_start',
  },
  agents: [],
};

const opencode: ConfiguredAgent = {
  id: 'opencode',
  name: 'OpenCode',
  enabled: true,
  source: 'custom',
  command: 'opencode',
  args: ['acp'],
  sort: 0,
};

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    i18n: { language: 'zh-CN' },
    t: (key: string, options?: Record<string, string>) => (
      options?.command ? `${key}:${options.command}` : key
    ),
  }),
}));

vi.mock('antd', async () => {
  const actual = await vi.importActual<typeof import('antd')>('antd');
  return {
    ...actual,
    message: { success: mocks.success, error: vi.fn(), warning: mocks.warning },
  };
});

vi.mock('@/components/shared/IconEditor', () => ({ IconEditor: () => null }));

vi.mock('@/lib/acpAgentIcon', () => ({
  AcpAgentIcon: () => <span data-testid="acp-agent-icon" />,
  decodeAcpAgentIcon: () => ({ type: null, value: null }),
  encodeAcpAgentIcon: () => null,
}));

vi.mock('@/stores/acpStore', () => ({
  useAcpStore: (selector: (state: Record<string, unknown>) => unknown) => selector({
    config,
    registry: { version: '1', agents: [] },
    loading: false,
    loadConfig: vi.fn(),
    loadRegistry: vi.fn(),
    setAgentEnabled: vi.fn(),
    previewFromRegistry: vi.fn(),
    addFromRegistry: vi.fn(),
    saveGeneral: vi.fn(),
    upsertCustom: mocks.upsertCustom,
    removeAgent: vi.fn(),
    reorderAgents: vi.fn(),
  }),
}));

vi.mock('@/stores/acpProbeStore', () => ({
  useAcpProbeStore: (selector: (state: Record<string, unknown>) => unknown) => selector({
    results: mocks.probeResults,
    probing: {},
    probeAgent: mocks.probeAgent,
    probeAll: mocks.probeAll,
    forget: mocks.forget,
  }),
}));

describe('AcpAgentSettings command probing', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    config.agents = [];
    mocks.probeResults = {};
    mocks.upsertCustom.mockResolvedValue(undefined);
  });

  it('splits a command line typed into the command field and warns when it is missing', async () => {
    mocks.probeAgent.mockResolvedValue({
      agentId: 'opencode',
      available: false,
      command: 'opencode acp',
      resolvedPath: null,
      message: 'missing',
    } satisfies AgentProbeResult);

    const { AcpAgentSettings } = await import('../AcpAgentSettings');
    render(<AcpAgentSettings />);
    fireEvent.click(screen.getAllByText('settings.acpAgents.addCustom')[0]);

    const dialog = await screen.findByRole('dialog');
    const [id, name, command] = within(dialog).getAllByRole('textbox');
    fireEvent.change(id, { target: { value: 'opencode' } });
    fireEvent.change(name, { target: { value: 'OpenCode' } });
    fireEvent.change(command, { target: { value: 'opencode acp' } });
    expect(within(dialog).getByText('settings.acpAgents.commandHint')).toBeTruthy();
    fireEvent.click(within(dialog).getByText('common.save'));

    await waitFor(() => {
      expect(mocks.warning).toHaveBeenCalledWith('settings.acpAgents.savedButUnavailable:opencode');
    });
    expect(mocks.upsertCustom).toHaveBeenCalledWith(expect.objectContaining({
      id: 'opencode',
      command: 'opencode',
      args: ['acp'],
    }));
    expect(mocks.probeAgent).toHaveBeenCalledWith('opencode');
    expect(mocks.success).not.toHaveBeenCalled();
  });

  it('shows the probe status on each Agent and re-probes on demand', async () => {
    config.agents = [opencode];
    mocks.probeResults = {
      opencode: {
        agentId: 'opencode',
        available: false,
        command: 'opencode acp',
        resolvedPath: null,
        message: 'missing',
      },
    };

    const { AcpAgentSettings } = await import('../AcpAgentSettings');
    render(<AcpAgentSettings />);

    expect(screen.getByText('settings.acpAgents.probeUnavailable')).toBeTruthy();
    await waitFor(() => expect(mocks.probeAll).toHaveBeenCalled());
    fireEvent.click(screen.getByRole('button', { name: 'settings.acpAgents.probeAction' }));
    expect(mocks.probeAgent).toHaveBeenCalledWith('opencode');
  });
});
