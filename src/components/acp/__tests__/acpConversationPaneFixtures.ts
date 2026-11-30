// Shared fixtures and lifecycle hooks for AcpConversationPane test files.
import { act } from '@testing-library/react';
import { afterEach, beforeAll, beforeEach, vi, type Mock } from 'vitest';
import { useAcpStore } from '@/stores/acpStore';
import type { AcpSessionSnapshot } from '@/types/acp';

export const sessionSnapshot: AcpSessionSnapshot = {
  sessionId: 'acp-session-1',
  modes: null,
  agentCapabilities: { loadSession: true },
  configOptions: [
    {
      id: 'mode',
      name: 'Permission',
      category: 'mode',
      type: 'select',
      currentValue: 'read-only',
      options: [
        { value: 'read-only', name: 'Request approval' },
        { value: 'agent', name: 'Agent' },
        { value: 'agent-full-access', name: 'Full access' },
      ],
    },
    {
      id: 'collaboration_mode',
      name: 'Collaboration mode',
      category: 'mode',
      type: 'select',
      currentValue: 'default',
      options: [
        { value: 'default', name: 'Default' },
        { value: 'plan', name: 'Plan' },
      ],
    },
    {
      id: 'model',
      name: 'Model',
      category: 'model',
      type: 'select',
      currentValue: 'gpt-5.6-codex',
      options: [{ value: 'gpt-5.6-codex', name: 'GPT-5.6 Codex' }],
    },
    {
      id: 'reasoning_effort',
      name: 'Reasoning',
      category: 'thought_level',
      type: 'select',
      currentValue: 'high',
      options: [{ value: 'high', name: 'High' }],
    },
  ],
};

/**
 * Registers the common jsdom polyfills, store reset, and default invoke
 * responses. Call inside the test file's top-level `describe`.
 */
export function installAcpConversationPaneHooks(invokeMock: Mock) {
  beforeAll(() => {
    vi.stubGlobal('IntersectionObserver', class {
      observe() {}
      unobserve() {}
      disconnect() {}
    });
    // jsdom does not implement Element.scrollTo; Bubble.List uses it for stick-to-bottom.
    if (typeof Element !== 'undefined' && !Element.prototype.scrollTo) {
      Element.prototype.scrollTo = function scrollToPolyfill() {};
    }
  });

  afterEach(async () => {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 250));
    });
  });

  beforeEach(() => {
    vi.clearAllMocks();
    useAcpStore.setState(useAcpStore.getInitialState(), true);
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'acp_git_info') {
        return { branch: null, branches: [], isRepo: false };
      }
      if (command === 'acp_prepare_session') return sessionSnapshot;
      if (command === 'acp_cancel') return true;
      if (command === 'acp_set_config_option') return sessionSnapshot;
      throw new Error(`Unexpected invoke: ${command}`);
    });

    useAcpStore.setState({
      config: {
        general: {
          idleTimeoutSecs: 300,
          maxConcurrentProcesses: 2,
          permissionDefault: 'default',
          registryRefresh: 'manual',
        },
        agents: [
          {
            id: 'codex',
            name: 'Codex',
            enabled: true,
            source: 'builtin',
            command: 'codex',
            args: ['acp'],
            sort: 0,
          },
        ],
      },
      projects: [
        {
          id: 'project-1',
          name: 'AQBot',
          root_path: '/tmp/aqbot',
          kind: 'project',
          sort_order: 0,
          created_at: '2026-08-08T00:00:00Z',
          updated_at: '2026-08-08T00:00:00Z',
        },
      ],
      threads: [
        {
          id: 'thread-1',
          project_id: 'project-1',
          agent_id: 'codex',
          title: 'Running task',
          runtime_status: 'running',
          is_pinned: 0,
          sort_order: 0,
          created_at: '2026-08-08T00:00:00Z',
          updated_at: '2026-08-08T00:00:00Z',
        },
      ],
      messages: [],
      activeProjectId: 'project-1',
      activeThreadId: 'thread-1',
      runningByThread: { 'thread-1': true },
      turnActivityByThread: {},
      statusByThread: { 'thread-1': 'Generating' },
      agentReadinessById: {},
      pendingPermissions: {},
      // Seed session so permission/model controls render without racing prepareSession.
      sessionByThread: { 'thread-1': sessionSnapshot },
      preparingByThread: {},
      cancellingByThread: {},
      planByThread: {},
      spawnModelByThread: {},
      spawnReasoningByThread: {},
    });
  });
}
