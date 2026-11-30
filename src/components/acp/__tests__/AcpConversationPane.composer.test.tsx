import { App } from 'antd';
import {
  act,
  createEvent,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { useAcpStore } from '@/stores/acpStore';
import type { AcpSessionConfigSelectOption, AcpSessionSnapshot } from '@/types/acp';
import { translateZhCN } from '@/test/i18nTestTranslator';
import { AcpConversationPane } from '../AcpConversationPane';
import { installAcpConversationPaneHooks, sessionSnapshot } from './acpConversationPaneFixtures';

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));

vi.mock('@/lib/invoke', async (importOriginal) => {
  const original = await importOriginal<typeof import('@/lib/invoke')>();
  return {
    ...original,
    invoke: invokeMock,
  };
});

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({
    t: translateZhCN,
  }),
}));

vi.mock('@/components/chat/chatMarkdownShared', async () =>
  (await import('./acpConversationPaneMocks')).createChatMarkdownSharedMock());

vi.mock('@/lib/acpAgentIcon', async () =>
  (await import('./acpConversationPaneMocks')).createAcpAgentIconMock());

vi.mock('@/lib/providerIcons', async () =>
  (await import('./acpConversationPaneMocks')).createProviderIconsMock());

vi.mock('../AcpToolCallNode', () => ({
  AcpToolCallNode: () => null,
}));

describe('AcpConversationPane composer drafts and attachments', () => {
  installAcpConversationPaneHooks(invokeMock);

  it('sends a selected image attachment when the agent advertises image capability', async () => {
    useAcpStore.setState({
      runningByThread: { 'thread-1': false },
      sessionByThread: {
        'thread-1': {
          ...sessionSnapshot,
          agentCapabilities: {
            ...sessionSnapshot.agentCapabilities,
            promptCapabilities: { image: true },
          },
        },
      },
    });
    invokeMock.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === 'acp_git_info') return { branch: null, branches: [], isRepo: false };
      if (command === 'acp_prompt') {
        return {
          userMessage: {
            id: 'user-image',
            thread_id: 'thread-1',
            role: 'user',
            content: '附件',
            status: 'done',
            attachments: [{
              id: 'stored-image',
              file_type: 'image/png',
              file_name: 'diagram.png',
              file_path: 'images/stored_diagram.png',
              file_size: 5,
            }],
            created_at: '2026-08-08T00:00:01Z',
          },
          assistantMessage: {
            id: 'assistant-image',
            thread_id: 'thread-1',
            role: 'assistant',
            content: '',
            status: 'streaming',
            attachments: [],
            created_at: '2026-08-08T00:00:02Z',
          },
        };
      }
      throw new Error(`Unexpected invoke: ${command} ${JSON.stringify(args)}`);
    });

    const { container } = render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    const fileInput = container.querySelector<HTMLInputElement>('input[type="file"]');
    const image = new File(['image'], 'diagram.png', { type: 'image/png' });

    fireEvent.change(fileInput!, { target: { files: [image] } });
    expect(await screen.findByText('diagram.png')).toBeInTheDocument();
    fireEvent.click(container.querySelector('.lucide-arrow-up')!.closest('button')!);

    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith('acp_prompt', expect.objectContaining({
        threadId: 'thread-1',
        prompt: '（附件）',
        attachments: [{
          file_name: 'diagram.png',
          file_type: 'image/png',
          file_size: 5,
          data: 'aW1hZ2U=',
        }],
      }));
    });
  });

  it('rejects images without capability but still sends an arbitrary ordinary file', async () => {
    useAcpStore.setState({ runningByThread: { 'thread-1': false } });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'acp_git_info') return { branch: null, branches: [], isRepo: false };
      if (command === 'acp_prompt') {
        return {
          userMessage: {
            id: 'user-archive',
            thread_id: 'thread-1',
            role: 'user',
            content: '附件',
            status: 'done',
            attachments: [{
              id: 'stored-archive',
              file_type: 'application/zip',
              file_name: 'sources.zip',
              file_path: 'files/stored_sources.zip',
              file_size: 3,
            }],
            created_at: '2026-08-08T00:00:01Z',
          },
          assistantMessage: {
            id: 'assistant-archive',
            thread_id: 'thread-1',
            role: 'assistant',
            content: '',
            status: 'streaming',
            attachments: [],
            created_at: '2026-08-08T00:00:02Z',
          },
        };
      }
      throw new Error(`Unexpected invoke: ${command}`);
    });

    const { container } = render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    const fileInput = container.querySelector<HTMLInputElement>('input[type="file"]');

    fireEvent.change(fileInput!, {
      target: { files: [new File(['image'], 'blocked.png', { type: 'image/png' })] },
    });
    expect(await screen.findByText('当前 Agent 不支持图片输入')).toBeInTheDocument();
    expect(screen.queryByText('blocked.png')).not.toBeInTheDocument();

    fireEvent.change(fileInput!, {
      target: { files: [new File(['zip'], 'sources.zip', { type: 'application/zip' })] },
    });
    expect(await screen.findByText('sources.zip')).toBeInTheDocument();
    fireEvent.click(container.querySelector('.lucide-arrow-up')!.closest('button')!);

    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith('acp_prompt', expect.objectContaining({
        threadId: 'thread-1',
        prompt: '（附件）',
        attachments: [{
          file_name: 'sources.zip',
          file_type: 'application/zip',
          file_size: 3,
          data: 'emlw',
        }],
      }));
    });
  });

  it('keeps a pending image when capability changes and blocks sending until supported', async () => {
    const imageSnapshot: AcpSessionSnapshot = {
      ...sessionSnapshot,
      agentCapabilities: {
        ...sessionSnapshot.agentCapabilities,
        promptCapabilities: { image: true },
      },
    };
    useAcpStore.setState({
      runningByThread: { 'thread-1': false },
      sessionByThread: { 'thread-1': imageSnapshot },
    });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'acp_git_info') return { branch: null, branches: [], isRepo: false };
      throw new Error(`Unexpected invoke: ${command}`);
    });
    const { container } = render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    const fileInput = container.querySelector<HTMLInputElement>('input[type="file"]');
    fireEvent.change(fileInput!, {
      target: { files: [new File(['image'], 'pending.png', { type: 'image/png' })] },
    });
    expect(await screen.findByText('pending.png')).toBeInTheDocument();

    act(() => {
      useAcpStore.setState({
        sessionByThread: {
          'thread-1': {
            ...imageSnapshot,
            agentCapabilities: {
              ...imageSnapshot.agentCapabilities,
              promptCapabilities: { image: false },
            },
          },
        },
      });
    });

    await waitFor(() => expect(screen.getByText('pending.png')).toBeInTheDocument());
    fireEvent.click(container.querySelector('.lucide-arrow-up')!.closest('button')!);
    expect(await screen.findByText('当前 Agent 不支持图片输入')).toBeInTheDocument();
    expect(screen.getByText('pending.png')).toBeInTheDocument();
    expect(invokeMock).not.toHaveBeenCalledWith('acp_prompt', expect.anything());
  });

  it('collapses a long paste and expands it into the ACP prompt', async () => {
    useAcpStore.setState({ runningByThread: { 'thread-1': false } });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'acp_git_info') return { branch: null, branches: [], isRepo: false };
      if (command === 'acp_prompt') {
        return {
          userMessage: {
            id: 'user-paste',
            thread_id: 'thread-1',
            role: 'user',
            content: 'expanded',
            status: 'done',
            attachments: [],
            created_at: '2026-08-08T00:00:01Z',
          },
          assistantMessage: {
            id: 'assistant-paste',
            thread_id: 'thread-1',
            role: 'assistant',
            content: '',
            status: 'streaming',
            attachments: [],
            created_at: '2026-08-08T00:00:02Z',
          },
        };
      }
      throw new Error(`Unexpected invoke: ${command}`);
    });
    const { container } = render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    const textarea = screen.getByPlaceholderText('做点什么…') as HTMLTextAreaElement;
    const longText = 'long ACP context '.repeat(180);
    fireEvent(textarea, createEvent.paste(textarea, {
      clipboardData: {
        items: [],
        getData: (type: string) => (type === 'text/plain' ? longText : ''),
      },
    }));

    expect(textarea).toHaveValue('[[paste:#1]]');
    fireEvent.click(container.querySelector('.lucide-arrow-up')!.closest('button')!);

    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith('acp_prompt', expect.objectContaining({
        threadId: 'thread-1',
        prompt: expect.stringContaining(longText),
      }));
    });
  });

  it('restores text and attachments when ACP prompt submission fails', async () => {
    useAcpStore.setState({ runningByThread: { 'thread-1': false } });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'acp_git_info') return { branch: null, branches: [], isRepo: false };
      if (command === 'acp_prompt') throw new Error('schedule failed');
      throw new Error(`Unexpected invoke: ${command}`);
    });
    const { container } = render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    const fileInput = container.querySelector<HTMLInputElement>('input[type="file"]');
    const textarea = screen.getByPlaceholderText('做点什么…') as HTMLTextAreaElement;
    fireEvent.change(fileInput!, {
      target: { files: [new File(['data'], 'retry.bin', { type: 'application/octet-stream' })] },
    });
    fireEvent.change(textarea, { target: { value: 'retry this turn' } });
    expect(await screen.findByText('retry.bin')).toBeInTheDocument();
    fireEvent.click(container.querySelector('.lucide-arrow-up')!.closest('button')!);

    await waitFor(() => {
      expect(textarea).toHaveValue('retry this turn');
      expect(screen.getByText('retry.bin')).toBeInTheDocument();
    });
  });

  it('detaches the submitted attachment before reading and preserves the next draft', async () => {
    let pendingReader: FileReader | undefined;
    const readSpy = vi
      .spyOn(FileReader.prototype, 'readAsDataURL')
      .mockImplementation(function captureReader(this: FileReader) {
        pendingReader = this;
      });
    useAcpStore.setState({ runningByThread: { 'thread-1': false } });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'acp_git_info') return { branch: null, branches: [], isRepo: false };
      if (command === 'acp_prompt') {
        return {
          userMessage: {
            id: 'user-detached',
            thread_id: 'thread-1',
            role: 'user',
            content: '(attachment)',
            status: 'done',
            attachments: [],
            created_at: '2026-08-08T00:00:01Z',
          },
          assistantMessage: {
            id: 'assistant-detached',
            thread_id: 'thread-1',
            role: 'assistant',
            content: '',
            status: 'streaming',
            attachments: [],
            created_at: '2026-08-08T00:00:02Z',
          },
        };
      }
      throw new Error(`Unexpected invoke: ${command}`);
    });
    const { container } = render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    const fileInput = container.querySelector<HTMLInputElement>('input[type="file"]')!;
    fireEvent.change(fileInput, {
      target: { files: [new File(['A'], 'submitted.bin')] },
    });
    expect(await screen.findByText('submitted.bin')).toBeInTheDocument();

    fireEvent.click(container.querySelector('.lucide-arrow-up')!.closest('button')!);
    await waitFor(() => expect(screen.queryByText('submitted.bin')).not.toBeInTheDocument());
    expect(pendingReader).toBeDefined();

    fireEvent.change(fileInput, {
      target: { files: [new File(['B'], 'next.bin')] },
    });
    expect(await screen.findByText('next.bin')).toBeInTheDocument();
    Object.defineProperty(pendingReader!, 'result', {
      configurable: true,
      value: 'data:application/octet-stream;base64,QQ==',
    });
    await act(async () => {
      pendingReader!.onload?.(
        new ProgressEvent('load') as unknown as ProgressEvent<FileReader>,
      );
    });

    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith(
      'acp_prompt',
      expect.objectContaining({
        attachments: [expect.objectContaining({ file_name: 'submitted.bin' })],
      }),
    ));
    expect(screen.getByText('next.bin')).toBeInTheDocument();
    readSpy.mockRestore();
  });

  it('restores an attachment-only first turn after draft adoption fails to schedule', async () => {
    const createdThread = {
      id: 'thread-created',
      project_id: 'project-1',
      agent_id: 'codex',
      title: 'first.bin',
      runtime_status: 'idle',
      is_pinned: 0,
      sort_order: 0,
      created_at: '2026-08-08T00:00:00Z',
      updated_at: '2026-08-08T00:00:00Z',
    };
    useAcpStore.setState({
      threads: [],
      allThreads: [],
      messages: [],
      activeThreadId: null,
      runningByThread: {},
      sessionByThread: { 'draft:project-1:codex': sessionSnapshot },
    });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'acp_git_info') return { branch: null, branches: [], isRepo: false };
      if (command === 'acp_prepare_draft') return sessionSnapshot;
      if (command === 'acp_create_thread') return createdThread;
      if (command === 'acp_list_threads' || command === 'acp_list_all_threads') {
        return [createdThread];
      }
      if (command === 'acp_prompt') throw new Error('first turn schedule failed');
      throw new Error(`Unexpected invoke: ${command}`);
    });
    const { container } = render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    const fileInput = container.querySelector<HTMLInputElement>('input[type="file"]');
    fireEvent.change(fileInput!, {
      target: { files: [new File(['first'], 'first.bin')] },
    });
    expect(await screen.findByText('first.bin')).toBeInTheDocument();

    fireEvent.click(container.querySelector('.lucide-arrow-up')!.closest('button')!);

    await waitFor(() => {
      expect(useAcpStore.getState().activeThreadId).toBe('thread-created');
      expect(screen.getByText('first.bin')).toBeInTheDocument();
      expect(invokeMock).toHaveBeenCalledWith('acp_create_thread', expect.objectContaining({
        title: 'first.bin',
      }));
    });
  });

  it('does not prepare an already warm draft again before the first send', async () => {
    const createdThread = {
      id: 'thread-warm-draft',
      project_id: 'project-1',
      agent_id: 'codex',
      title: 'hello',
      runtime_status: 'idle',
      is_pinned: 0,
      sort_order: 0,
      created_at: '2026-08-08T00:00:00Z',
      updated_at: '2026-08-08T00:00:00Z',
    };
    useAcpStore.setState({
      threads: [],
      allThreads: [],
      messages: [],
      activeThreadId: null,
      runningByThread: {},
      sessionByThread: { 'draft:project-1:codex': sessionSnapshot },
    });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'acp_git_info') return { branch: null, branches: [], isRepo: false };
      if (command === 'acp_prepare_draft') {
        throw new Error('warm draft must not be prepared twice');
      }
      if (command === 'acp_create_thread') return createdThread;
      if (command === 'acp_list_threads' || command === 'acp_list_all_threads') {
        return [createdThread];
      }
      if (command === 'acp_prompt') {
        return {
          userMessage: {
            id: 'user-warm-draft',
            thread_id: createdThread.id,
            role: 'user',
            content: 'hello',
            status: 'done',
            attachments: [],
            created_at: '2026-08-08T00:00:01Z',
          },
          assistantMessage: {
            id: 'assistant-warm-draft',
            thread_id: createdThread.id,
            role: 'assistant',
            content: '',
            status: 'streaming',
            attachments: [],
            created_at: '2026-08-08T00:00:02Z',
          },
        };
      }
      throw new Error(`Unexpected invoke: ${command}`);
    });
    const { container } = render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    fireEvent.change(screen.getByPlaceholderText('做点什么…'), {
      target: { value: 'hello' },
    });
    fireEvent.click(container.querySelector('.lucide-arrow-up')!.closest('button')!);

    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith(
        'acp_prompt',
        expect.objectContaining({ threadId: createdThread.id, prompt: 'hello' }),
      );
    });
    expect(invokeMock).not.toHaveBeenCalledWith('acp_prepare_draft', expect.anything());
  });

  it('prepares and adopts a Recent draft when sending without a selected project', async () => {
    const recentProject = {
      id: 'recent-project',
      name: 'hello anywhere',
      root_path: '/tmp/aqbot-workspace/recent-project',
      kind: 'recent_draft' as const,
      sort_order: 1,
      created_at: '2026-08-08T00:00:00Z',
      updated_at: '2026-08-08T00:00:00Z',
    };
    const recentThread = {
      id: 'recent-thread',
      project_id: recentProject.id,
      agent_id: 'codex',
      title: 'hello anywhere',
      runtime_status: 'idle',
      is_pinned: 0,
      sort_order: 0,
      created_at: '2026-08-08T00:00:00Z',
      updated_at: '2026-08-08T00:00:00Z',
    };
    useAcpStore.setState({
      projects: [],
      threads: [],
      allThreads: [],
      messages: [],
      activeProjectId: null,
      activeThreadId: null,
      runningByThread: {},
      sessionByThread: {},
      projectsReady: true,
      threadsReady: true,
    });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'acp_ensure_recent_draft') return recentProject;
      if (command === 'acp_prepare_draft') return sessionSnapshot;
      if (command === 'acp_create_thread') return recentThread;
      if (command === 'acp_git_info') return { branch: null, branches: [], isRepo: false };
      if (command === 'acp_list_projects') {
        return [{ ...recentProject, kind: 'recent', name: recentThread.title }];
      }
      if (command === 'acp_list_threads' || command === 'acp_list_all_threads') {
        return [recentThread];
      }
      if (command === 'acp_prompt') {
        return {
          userMessage: {
            id: 'recent-user',
            thread_id: recentThread.id,
            role: 'user',
            content: 'hello anywhere',
            status: 'done',
            attachments: [],
            created_at: '2026-08-08T00:00:01Z',
          },
          assistantMessage: {
            id: 'recent-assistant',
            thread_id: recentThread.id,
            role: 'assistant',
            content: '',
            status: 'streaming',
            attachments: [],
            created_at: '2026-08-08T00:00:02Z',
          },
        };
      }
      throw new Error(`Unexpected invoke: ${command}`);
    });

    const { container } = render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    await screen.findByText('GPT-5.6 Codex');
    fireEvent.change(screen.getByPlaceholderText('做点什么…'), {
      target: { value: 'hello anywhere' },
    });
    fireEvent.click(container.querySelector('.lucide-arrow-up')!.closest('button')!);

    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith('acp_create_thread', {
      projectId: recentProject.id,
      agentId: 'codex',
      title: 'hello anywhere',
    }));
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith(
      'acp_prompt',
      expect.objectContaining({ threadId: recentThread.id, prompt: 'hello anywhere' }),
    ));
    expect(invokeMock).not.toHaveBeenCalledWith('acp_create_recent_thread', expect.anything());
    expect(useAcpStore.getState().activeProjectId).toBe(recentProject.id);
    expect(useAcpStore.getState().activeThreadId).toBe(recentThread.id);
    expect(useAcpStore.getState().sessionByThread[recentThread.id]).toEqual(sessionSnapshot);
  });

  it('shows adjustable permission, model, and reasoning controls before the first Recent prompt', async () => {
    const recentDraftProject = {
      id: 'recent-draft-project',
      name: 'New conversation',
      root_path: '/tmp/aqbot-workspace/recent-draft-project',
      kind: 'recent_draft' as const,
      sort_order: 1,
      created_at: '2026-08-08T00:00:00Z',
      updated_at: '2026-08-08T00:00:00Z',
    };
    const recentDraftSnapshot: AcpSessionSnapshot = {
      ...sessionSnapshot,
      configOptions: sessionSnapshot.configOptions.map((option) => {
        const flatOptions = (option.options ?? []).filter(
          (choice): choice is AcpSessionConfigSelectOption => 'value' in choice,
        );
        if (option.id === 'model') {
          return {
            ...option,
            options: [
              ...flatOptions,
              { value: 'gpt-5.6-mini', name: 'GPT-5.6 Mini' },
            ],
          };
        }
        if (option.id === 'reasoning_effort') {
          return {
            ...option,
            options: [
              { value: 'medium', name: 'Medium' },
              ...flatOptions,
            ],
          };
        }
        if (option.id === 'mode') {
          return {
            ...option,
            options: [
              ...flatOptions,
              { value: 'dontAsk', name: "Don't ask" },
            ],
          };
        }
        return option;
      }),
    };
    useAcpStore.setState({
      projects: [],
      threads: [],
      allThreads: [],
      messages: [],
      activeProjectId: null,
      activeThreadId: null,
      runningByThread: {},
      sessionByThread: {},
      preparingByThread: {},
      projectsReady: true,
      threadsReady: true,
    });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'acp_ensure_recent_draft') return recentDraftProject;
      if (command === 'acp_prepare_draft') return recentDraftSnapshot;
      if (command === 'acp_set_config_option') return recentDraftSnapshot;
      if (command === 'acp_git_info') {
        return { branch: null, branches: [], isRepo: false };
      }
      throw new Error(`Unexpected invoke: ${command}`);
    });

    const { container } = render(
      <App>
        <AcpConversationPane />
      </App>,
    );

    const pane = within(container);
    const user = userEvent.setup();
    const permission = await pane.findByText('每次询问');
    const model = pane.getByText('GPT-5.6 Codex');
    const reasoning = pane.getByText('High');
    const selectOpenMenuItem = async (label: string) => {
      const item = await waitFor(() => {
        const match = screen.queryAllByRole('menuitem').find(
          (candidate) => candidate.textContent?.includes(label),
        );
        expect(match).toBeDefined();
        return match!;
      });
      await user.click(item);
    };

    expect(permission.closest('button')).toBeEnabled();
    expect(model.closest('button')).toBeEnabled();
    expect(reasoning.closest('button')).toBeEnabled();
    expect(invokeMock).toHaveBeenCalledWith('acp_ensure_recent_draft');
    expect(invokeMock).toHaveBeenCalledWith('acp_prepare_draft', {
      projectId: recentDraftProject.id,
      agentId: 'codex',
      modelId: null,
      reasoningEffort: null,
    });

    await user.click(permission.closest('button')!);
    await selectOpenMenuItem('不询问（拒绝）');
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith('acp_set_config_option', {
      threadId: `draft:${recentDraftProject.id}:codex`,
      configId: 'mode',
      value: 'dontAsk',
    }));

    await user.click(pane.getByText('GPT-5.6 Codex').closest('button')!);
    await selectOpenMenuItem('GPT-5.6 Mini');
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith('acp_set_config_option', {
      threadId: `draft:${recentDraftProject.id}:codex`,
      configId: 'model',
      value: 'gpt-5.6-mini',
    }));

    await user.click(pane.getByText('High').closest('button')!);
    await selectOpenMenuItem('Medium');
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith('acp_set_config_option', {
      threadId: `draft:${recentDraftProject.id}:codex`,
      configId: 'reasoning_effort',
      value: 'medium',
    }));
    expect(invokeMock).not.toHaveBeenCalledWith('acp_prompt', expect.anything());
  });

  it('preserves typed Recent draft text while its hidden workspace materializes', async () => {
    let resolveRecentDraft!: (project: {
      id: string;
      name: string;
      root_path: string;
      kind: 'recent_draft';
      sort_order: number;
      created_at: string;
      updated_at: string;
    }) => void;
    const recentDraftProject = {
      id: 'delayed-recent-draft',
      name: 'New conversation',
      root_path: '/tmp/aqbot-workspace/delayed-recent-draft',
      kind: 'recent_draft' as const,
      sort_order: 1,
      created_at: '2026-08-08T00:00:00Z',
      updated_at: '2026-08-08T00:00:00Z',
    };
    const pendingRecentDraft = new Promise<typeof recentDraftProject>((resolve) => {
      resolveRecentDraft = resolve;
    });
    useAcpStore.setState({
      projects: [],
      threads: [],
      allThreads: [],
      messages: [],
      activeProjectId: null,
      activeThreadId: null,
      sessionByThread: {},
      preparingByThread: {},
      projectsReady: true,
      threadsReady: true,
    });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'acp_ensure_recent_draft') return pendingRecentDraft;
      if (command === 'acp_prepare_draft') return sessionSnapshot;
      if (command === 'acp_git_info') {
        return { branch: null, branches: [], isRepo: false };
      }
      throw new Error(`Unexpected invoke: ${command}`);
    });

    render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    const input = screen.getByPlaceholderText('做点什么…');
    fireEvent.change(input, { target: { value: 'keep this draft' } });

    await act(async () => {
      resolveRecentDraft(recentDraftProject);
      await pendingRecentDraft;
    });
    await screen.findByText('GPT-5.6 Codex');

    expect(input).toHaveValue('keep this draft');
  });

  it('offers a visible retry when the initial Recent draft preparation fails', async () => {
    const recentDraftProject = {
      id: 'retry-recent-draft',
      name: 'New conversation',
      root_path: '/tmp/aqbot-workspace/retry-recent-draft',
      kind: 'recent_draft' as const,
      sort_order: 1,
      created_at: '2026-08-08T00:00:00Z',
      updated_at: '2026-08-08T00:00:00Z',
    };
    let ensureCalls = 0;
    useAcpStore.setState({
      projects: [],
      threads: [],
      allThreads: [],
      messages: [],
      activeProjectId: null,
      activeThreadId: null,
      sessionByThread: {},
      preparingByThread: {},
      projectsReady: true,
      threadsReady: true,
    });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'acp_ensure_recent_draft') {
        ensureCalls += 1;
        if (ensureCalls === 1) throw new Error('workspace unavailable');
        return recentDraftProject;
      }
      if (command === 'acp_prepare_draft') return sessionSnapshot;
      if (command === 'acp_git_info') {
        return { branch: null, branches: [], isRepo: false };
      }
      throw new Error(`Unexpected invoke: ${command}`);
    });

    render(
      <App>
        <AcpConversationPane />
      </App>,
    );

    fireEvent.click(await screen.findByRole('button', { name: '重试连接' }));
    expect(await screen.findByText('GPT-5.6 Codex')).toBeInTheDocument();
    expect(ensureCalls).toBe(2);
  });

  it('merges active plan follow-up recovery into the composer without losing draft content', async () => {
    useAcpStore.setState({ runningByThread: { 'thread-1': false } });
    const view = render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    const textarea = screen.getByPlaceholderText('做点什么…') as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: 'new user note' } });
    textarea.setSelectionRange(textarea.value.length, textarea.value.length);
    const longText = 'preserved pasted context '.repeat(120);
    fireEvent(textarea, createEvent.paste(textarea, {
      clipboardData: {
        items: [],
        getData: (type: string) => (type === 'text/plain' ? longText : ''),
      },
    }));
    fireEvent.change(view.container.querySelector<HTMLInputElement>('input[type="file"]')!, {
      target: { files: [new File(['draft'], 'recovery-draft.txt')] },
    });
    expect(await screen.findByText('recovery-draft.txt')).toBeInTheDocument();

    act(() => {
      useAcpStore.setState((state) => ({
        composerDraftsByScope: {
          ...state.composerDraftsByScope,
          'project-1:thread-1': {
            value: '',
            snippets: [],
            files: [],
            recovery: {
              id: 'codex-plan-review',
              text: 'Keep the data path unchanged',
              error: 'Error: follow-up unavailable',
            },
          },
        },
      }));
    });

    await waitFor(() => {
      expect(textarea.value).toContain('new user note');
      expect(textarea.value).toContain('[[paste:#1]]');
      expect(textarea.value).toContain('Keep the data path unchanged');
    });
    expect(screen.getByText('recovery-draft.txt')).toBeInTheDocument();
    expect(await screen.findByText('Error: follow-up unavailable')).toBeInTheDocument();
    expect(useAcpStore.getState().composerDraftsByScope['project-1:thread-1']?.recovery)
      .toBeUndefined();

    view.unmount();
    const savedDraft = useAcpStore.getState().composerDraftsByScope['project-1:thread-1'];
    expect(savedDraft?.snippets).toEqual([
      expect.objectContaining({ content: longText, index: 1 }),
    ]);
    expect(savedDraft?.files.map((file) => file.name)).toEqual(['recovery-draft.txt']);
  });

  it('restores plan follow-up recovery when its inactive thread is opened', async () => {
    const otherThread = {
      ...useAcpStore.getState().threads[0],
      id: 'thread-2',
      title: 'Other task',
      runtime_status: 'idle',
    };
    const inactiveSnippet = {
      id: 'paste-inactive',
      content: 'inactive pasted context',
      lineCount: 1,
      index: 1,
    };
    const inactiveFile = new File(['inactive'], 'inactive-recovery.txt');
    useAcpStore.setState((state) => ({
      threads: [...state.threads, otherThread],
      allThreads: [...state.threads, otherThread],
      runningByThread: { 'thread-1': false, 'thread-2': false },
      sessionByThread: {
        'thread-1': sessionSnapshot,
        'thread-2': sessionSnapshot,
      },
      composerDraftsByScope: {
        'project-1:thread-2': {
          value: 'inactive note [[paste:#1]]',
          snippets: [inactiveSnippet],
          files: [inactiveFile],
          recovery: {
            id: 'codex-plan-review-thread-2',
            text: 'Revise the inactive plan',
            error: 'Error: inactive follow-up unavailable',
          },
        },
      },
    }));
    render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    const textarea = screen.getByPlaceholderText('做点什么…') as HTMLTextAreaElement;
    expect(textarea).toHaveValue('');

    act(() => {
      useAcpStore.setState({ activeThreadId: 'thread-2', messages: [] });
    });

    await waitFor(() => {
      expect(textarea.value).toContain('inactive note [[paste:#1]]');
      expect(textarea.value).toContain('Revise the inactive plan');
    });
    expect(await screen.findByText('inactive-recovery.txt')).toBeInTheDocument();
    expect(await screen.findByText('Error: inactive follow-up unavailable')).toBeInTheDocument();
  });

  it('does not restore a failed turn into a different thread composer', async () => {
    let rejectPrompt!: (reason: Error) => void;
    const otherThread = {
      ...useAcpStore.getState().threads[0],
      id: 'thread-2',
      title: 'Other task',
      runtime_status: 'idle',
    };
    useAcpStore.setState((state) => ({
      threads: [...state.threads, otherThread],
      allThreads: [...state.threads, otherThread],
      runningByThread: { 'thread-1': false, 'thread-2': false },
      sessionByThread: {
        'thread-1': sessionSnapshot,
        'thread-2': sessionSnapshot,
      },
    }));
    invokeMock.mockImplementation((command: string) => {
      if (command === 'acp_git_info') {
        return Promise.resolve({ branch: null, branches: [], isRepo: false });
      }
      if (command === 'acp_prompt') {
        return new Promise((_, reject) => {
          rejectPrompt = reject;
        });
      }
      return Promise.reject(new Error(`Unexpected invoke: ${command}`));
    });
    const { container } = render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    const fileInput = container.querySelector<HTMLInputElement>('input[type="file"]');
    const textarea = screen.getByPlaceholderText('做点什么…') as HTMLTextAreaElement;
    fireEvent.change(fileInput!, {
      target: { files: [new File(['old'], 'old-scope.bin')] },
    });
    fireEvent.change(textarea, { target: { value: 'old scope text' } });
    fireEvent.click(container.querySelector('.lucide-arrow-up')!.closest('button')!);
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith(
      'acp_prompt',
      expect.objectContaining({ threadId: 'thread-1' }),
    ));

    act(() => {
      useAcpStore.setState({ activeThreadId: 'thread-2', messages: [] });
    });
    await waitFor(() => expect(screen.queryByText('old-scope.bin')).not.toBeInTheDocument());
    await act(async () => rejectPrompt(new Error('old request failed')));

    await waitFor(() => {
      expect(screen.queryByText('old-scope.bin')).not.toBeInTheDocument();
      expect(screen.getByPlaceholderText('做点什么…')).toHaveValue('');
    });
  });

  it('keeps unsent text scoped to the thread where it was drafted', async () => {
    const otherThread = {
      ...useAcpStore.getState().threads[0],
      id: 'thread-2',
      title: 'Other task',
      runtime_status: 'idle',
    };
    useAcpStore.setState((state) => ({
      threads: [...state.threads, otherThread],
      allThreads: [...state.threads, otherThread],
      runningByThread: { 'thread-1': false, 'thread-2': false },
      sessionByThread: {
        'thread-1': sessionSnapshot,
        'thread-2': sessionSnapshot,
      },
    }));
    const { container } = render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    const textarea = screen.getByPlaceholderText('做点什么…') as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: 'thread one draft' } });
    fireEvent.change(container.querySelector<HTMLInputElement>('input[type="file"]')!, {
      target: { files: [new File(['draft'], 'thread-one.bin')] },
    });
    expect(await screen.findByText('thread-one.bin')).toBeInTheDocument();

    act(() => {
      useAcpStore.setState({ activeThreadId: 'thread-2', messages: [] });
    });
    await waitFor(() => expect(textarea).toHaveValue(''));
    expect(screen.queryByText('thread-one.bin')).not.toBeInTheDocument();
    fireEvent.change(textarea, { target: { value: 'thread two draft' } });

    act(() => {
      useAcpStore.setState({ activeThreadId: 'thread-1', messages: [] });
    });
    await waitFor(() => expect(textarea).toHaveValue('thread one draft'));
    expect(await screen.findByText('thread-one.bin')).toBeInTheDocument();
  });

  it('keeps the current project draft when changing the Agent before the first turn', async () => {
    const imageCapableSnapshot: AcpSessionSnapshot = {
      ...sessionSnapshot,
      agentCapabilities: {
        ...sessionSnapshot.agentCapabilities,
        promptCapabilities: { image: true },
      },
    };
    useAcpStore.setState((state) => ({
      config: {
        ...state.config!,
        agents: [
          ...state.config!.agents,
          {
            id: 'grok-build',
            name: 'Grok Build',
            enabled: true,
            source: 'builtin',
            command: 'grok',
            args: ['acp'],
            sort: 1,
          },
        ],
      },
      activeThreadId: null,
      threads: [],
      messages: [],
      runningByThread: {},
      sessionByThread: {
        'draft:project-1:codex': imageCapableSnapshot,
        'draft:project-1:grok-build': imageCapableSnapshot,
      },
    }));
    const user = userEvent.setup();
    const { container } = render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    const textarea = screen.getByPlaceholderText('做点什么…');
    fireEvent.change(textarea, { target: { value: 'keep this project draft' } });
    fireEvent.change(container.querySelector<HTMLInputElement>('input[type="file"]')!, {
      target: {
        files: [
          new File(['image'], 'draft-image.png', { type: 'image/png' }),
          new File(['notes'], 'draft-notes.md', { type: 'text/markdown' }),
        ],
      },
    });
    expect(await screen.findByText('draft-image.png')).toBeInTheDocument();
    expect(screen.getByText('draft-notes.md')).toBeInTheDocument();

    const codexButton = await waitFor(() => {
      const button = within(container).getAllByRole('button').find(
        (candidate) => candidate.textContent?.trim() === 'Codex',
      );
      expect(button).toBeDefined();
      return button!;
    });
    await user.click(codexButton);
    await user.click(await screen.findByRole('menuitem', { name: /Grok Build/i }));

    await waitFor(() => expect(textarea).toHaveValue('keep this project draft'));
    expect(screen.getByText('draft-image.png')).toBeInTheDocument();
    expect(screen.getByText('draft-notes.md')).toBeInTheDocument();
  });

  it('restores the active conversation draft after leaving and reopening Agent', async () => {
    const imageCapableSnapshot: AcpSessionSnapshot = {
      ...sessionSnapshot,
      agentCapabilities: {
        ...sessionSnapshot.agentCapabilities,
        promptCapabilities: { image: true },
      },
    };
    useAcpStore.setState({
      runningByThread: { 'thread-1': false },
      sessionByThread: { 'thread-1': imageCapableSnapshot },
    });
    const firstVisit = render(
      <App>
        <AcpConversationPane />
      </App>,
    );
    fireEvent.change(screen.getByPlaceholderText('做点什么…'), {
      target: { value: 'draft survives module navigation' },
    });
    fireEvent.change(
      firstVisit.container.querySelector<HTMLInputElement>('input[type="file"]')!,
      {
        target: {
          files: [
            new File(['image'], 'module-image.png', { type: 'image/png' }),
            new File(['file'], 'module-file.txt', { type: 'text/plain' }),
          ],
        },
      },
    );
    expect(await screen.findByText('module-image.png')).toBeInTheDocument();
    expect(screen.getByText('module-file.txt')).toBeInTheDocument();

    firstVisit.unmount();
    render(
      <App>
        <AcpConversationPane />
      </App>,
    );

    await waitFor(() => expect(screen.getByPlaceholderText('做点什么…'))
      .toHaveValue('draft survives module navigation'));
    expect(screen.getByText('module-image.png')).toBeInTheDocument();
    expect(screen.getByText('module-file.txt')).toBeInTheDocument();
  });

  it('renders persisted user attachment names in message history', async () => {
    useAcpStore.setState({
      runningByThread: { 'thread-1': false },
      messages: [{
        id: 'user-with-file',
        thread_id: 'thread-1',
        role: 'user',
        content: '请检查这个文件',
        status: 'done',
        attachments: [{
          id: 'stored-file',
          file_type: 'application/x-tar',
          file_name: 'workspace.tar',
          file_path: 'files/stored_workspace.tar',
          file_size: 128,
        }],
        created_at: '2026-08-08T00:00:01Z',
      }],
    });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'acp_git_info') return { branch: null, branches: [], isRepo: false };
      if (command === 'check_attachment_exists') return true;
      throw new Error(`Unexpected invoke: ${command}`);
    });

    render(
      <App>
        <AcpConversationPane />
      </App>,
    );

    expect(await screen.findByText('请检查这个文件')).toBeInTheDocument();
    expect(await screen.findByText('workspace.tar')).toBeInTheDocument();
  });

});
